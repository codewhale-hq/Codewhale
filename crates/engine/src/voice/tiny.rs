use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Result, anyhow, ensure};
use codewhale_runtime::config::Config;

use super::packs::{InstalledPack, Pack, base_language, installed_pack_for, pack_for_language};
use super::{DictateError, SAMPLE_RATE};

const BEAM: usize = 4;
const MAX_THREADS: usize = 4;
const FEED_SAMPLES: usize = SAMPLE_RATE * 4;
const LEAD_IN_SAMPLES: usize = SAMPLE_RATE / 2;
const IDLE_RELEASE: Duration = Duration::from_secs(120);

pub(super) const SUPPORTED: bool = cfg!(not(target_arch = "arm"));

static RECOGNITION: LazyLock<Arc<tokio::sync::Semaphore>> =
    LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(1)));
static LOADED: Mutex<Loaded> = Mutex::new(Loaded {
    models: None,
    uses: 0,
});

struct Loaded {
    models: Option<(PathBuf, Arc<engine::Models>)>,
    uses: u64,
}

fn loaded() -> std::sync::MutexGuard<'static, Loaded> {
    LOADED.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn forget_loaded_models() {
    loaded().models = None;
}

struct Release(u64);

impl Release {
    fn schedule(self) {
        tokio::spawn(async move {
            tokio::time::sleep(IDLE_RELEASE).await;
            self.now();
        });
    }

    fn now(self) {
        let mut loaded = loaded();
        if loaded.uses == self.0 {
            loaded.models = None;
        }
    }
}

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub fn normalize_language(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_lowercase().replace('_', "-");
    if value.is_empty() || value == "auto" {
        return None;
    }
    Some(match value.as_str() {
        "zh-hant" | "zh-tw" | "zh-hk" | "zh-mo" => "zh-tw".into(),
        "zh-hans" | "zh-cn" | "zh-sg" => "zh".into(),
        _ => value,
    })
}

pub fn dictation_language(config: &Config) -> String {
    config
        .voice
        .as_ref()
        .and_then(|voice| normalize_language(voice.language.as_deref()?))
        .or_else(|| {
            let locale = codewhale_runtime::settings::Settings::load_read_only()
                .map(|settings| settings.locale)
                .unwrap_or_default();
            normalize_language(codewhale_localization::resolve_locale(&locale).tag())
        })
        .unwrap_or_else(|| "en".into())
}

pub(super) fn installed(config: &Config) -> Option<InstalledPack> {
    SUPPORTED
        .then(|| installed_pack_for(&dictation_language(config)))
        .flatten()
}

pub(super) fn ready(config: &Config) -> Result<InstalledPack, DictateError> {
    let language = dictation_language(config);
    if !SUPPORTED || pack_for_language(&language).is_none() {
        return Err(DictateError::LocalLanguageUnavailable(language));
    }
    installed_pack_for(&language).ok_or(DictateError::LocalPackMissing(language))
}

pub(super) async fn transcribe(config: &Config, samples: &[i16]) -> Result<String, DictateError> {
    let failed = |error: String| DictateError::Transcription(error);
    let permit = RECOGNITION
        .clone()
        .acquire_owned()
        .await
        .map_err(|error| failed(error.to_string()))?;
    let config = config.clone();
    let samples = samples.to_vec();
    let cancelled = Arc::new(AtomicBool::new(false));
    let _cancel = CancelOnDrop(cancelled.clone());
    let (text, release) = super::voice_probe(move || {
        let _permit = permit;
        let installed = ready(&config)?;
        let language = dictation_language(&config);
        recognize_cached(&installed, &language, &samples, &cancelled)
            .map_err(|error| failed(error.to_string()))
    })
    .await
    .map_err(|error| failed(error.to_string()))??;
    release.schedule();
    Ok(text)
}

fn recognize_cached(
    installed: &InstalledPack,
    language: &str,
    samples: &[i16],
    cancelled: &AtomicBool,
) -> Result<(String, Release)> {
    let text = contained(|| {
        let models = cached_models(installed)?;
        recognize(&models, language, samples, cancelled)
    })
    .inspect_err(|_| forget_loaded_models())?;
    let mut loaded = loaded();
    loaded.uses += 1;
    Ok((text, Release(loaded.uses)))
}

fn contained<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(anyhow!("the local speech engine stopped unexpectedly")))
}

fn cached_models(installed: &InstalledPack) -> Result<Arc<engine::Models>> {
    if let Some((path, models)) = &loaded().models
        && *path == installed.path
    {
        return Ok(models.clone());
    }
    forget_loaded_models();
    let models = Arc::new(load(&installed.path, &installed.vad)?);
    loaded().models = Some((installed.path.clone(), models.clone()));
    Ok(models)
}

fn load(pack: &Path, vad: &Path) -> Result<engine::Models> {
    let mut models = engine::Models::load_file(pack, vad).map_err(|error| {
        anyhow!(
            "the installed speech pack cannot be read ({error}); run codewhale voice remove, then codewhale voice setup"
        )
    })?;
    models.set_threads(
        std::thread::available_parallelism().map_or(1, |threads| threads.get().min(MAX_THREADS)),
    );
    Ok(models)
}

pub(super) fn verify_loads(pack: &Pack, path: &Path, vad: &Path) -> Result<()> {
    contained(|| {
        let models = load(path, vad)?;
        let codes = models.langs();
        ensure!(
            pack.languages
                .iter()
                .all(|language| codes.iter().any(|code| base_language(
                    &code.to_ascii_lowercase().replace('_', "-")
                ) == *language)),
            "speech pack {} does not contain its listed languages",
            pack.name
        );
        Ok(())
    })
}

fn recognize(
    models: &engine::Models,
    language: &str,
    samples: &[i16],
    cancelled: &AtomicBool,
) -> Result<String> {
    let mut recognition = engine::Transcription::new(models, language, BEAM)
        .or_else(|_| engine::Transcription::new(models, base_language(language), BEAM))
        .map_err(|error| anyhow!(error))?;
    let mut text = String::new();
    recognition.push(&[0.0; LEAD_IN_SAMPLES]);
    for block in samples.chunks(FEED_SAMPLES) {
        let block: Vec<f32> = block
            .iter()
            .map(|&sample| f32::from(sample) / 32_768.0)
            .collect();
        recognition.push(&block);
        drain(&mut recognition, &mut text, cancelled)?;
    }
    recognition.finish();
    drain(&mut recognition, &mut text, cancelled)?;
    Ok(text)
}

fn drain(
    recognition: &mut engine::Transcription<'_>,
    text: &mut String,
    cancelled: &AtomicBool,
) -> Result<()> {
    loop {
        ensure!(
            !cancelled.load(Ordering::Relaxed),
            "dictation was cancelled"
        );
        let Some(words) = recognition.next() else {
            return Ok(());
        };
        for word in words {
            append_word(text, &word.text, word.join);
        }
    }
}

fn append_word(text: &mut String, word: &str, join: bool) {
    let touches = |c: Option<char>| c.is_some_and(written_without_spaces);
    if !(text.is_empty()
        || join
        || touches(text.chars().next_back()) && touches(word.chars().next()))
    {
        text.push(' ');
    }
    text.push_str(word);
}

fn written_without_spaces(c: char) -> bool {
    matches!(c, '\u{2E80}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FF65}' | '\u{20000}'..='\u{3FFFF}')
}

#[cfg(not(target_arch = "arm"))]
use tinyasr as engine;

#[cfg(target_arch = "arm")]
mod engine {
    pub enum Models {}
    pub struct Word {
        pub text: String,
        pub join: bool,
    }
    pub struct Transcription<'m>(&'m Models);

    impl Models {
        pub fn load_file(_: &std::path::Path, _: &std::path::Path) -> Result<Models, &'static str> {
            Err("local speech recognition is unavailable on this processor")
        }
        pub fn set_threads(&mut self, _: usize) {}
        pub fn langs(&self) -> Vec<&str> {
            match *self {}
        }
    }

    impl<'m> Transcription<'m> {
        pub fn new(models: &'m Models, _: &str, _: usize) -> Result<Self, String> {
            match *models {}
        }
        pub fn push(&mut self, _: &[f32]) {}
        pub fn finish(&mut self) {}
    }

    impl Iterator for Transcription<'_> {
        type Item = Vec<Word>;
        fn next(&mut self) -> Option<Vec<Word>> {
            match *self.0 {}
        }
    }
}

#[cfg(test)]
#[path = "tests/tiny.rs"]
mod tests;
