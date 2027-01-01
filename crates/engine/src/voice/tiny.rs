use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, anyhow, ensure};
use codewhale_runtime::config::Config;

use super::packs::{
    InstalledPack, Pack, base_language, detector_intact, installed_pack_for, pack_for_language,
};
use super::{DictateError, SAMPLE_RATE};

const BEAM: usize = 4;
const MAX_THREADS: usize = 4;
const FEED_SAMPLES: usize = SAMPLE_RATE * 4;
const LEAD_IN_SAMPLES: usize = SAMPLE_RATE / 2;
const IDLE_RELEASE: Duration = Duration::from_secs(120);

pub const SUPPORTED: bool = cfg!(not(target_arch = "arm"));

static RECOGNITION: LazyLock<Arc<tokio::sync::Semaphore>> =
    LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(1)));
static LOADED: Mutex<Loaded> = Mutex::new(Loaded {
    models: None,
    uses: 0,
});

static VERIFIED: Mutex<Vec<InstalledFiles>> = Mutex::new(Vec::new());

struct Loaded {
    models: Option<(InstalledFiles, Arc<engine::Models>)>,
    uses: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct InstalledFiles([(PathBuf, u64, Option<SystemTime>); 2]);

impl InstalledFiles {
    fn of(installed: &InstalledPack) -> Result<Self> {
        let identity = |path: &Path| {
            let meta = path
                .metadata()
                .with_context(|| format!("cannot read {}", path.display()))?;
            anyhow::Ok((path.to_owned(), meta.len(), meta.modified().ok()))
        };
        Ok(Self([
            identity(&installed.path)?,
            identity(&installed.vad)?,
        ]))
    }
}

fn verified() -> std::sync::MutexGuard<'static, Vec<InstalledFiles>> {
    VERIFIED.lock().unwrap_or_else(PoisonError::into_inner)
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
    locate(SUPPORTED, &dictation_language(config)).ok()
}

fn locate(supported: bool, language: &str) -> Result<InstalledPack, DictateError> {
    if !supported {
        return Err(DictateError::LocalProcessorUnsupported);
    }
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    if !language.bytes().all(plain) || pack_for_language(language).is_none() {
        return Err(DictateError::LocalLanguageUnavailable(language.into()));
    }
    installed_pack_for(language).ok_or_else(|| DictateError::LocalPackMissing(language.into()))
}

pub(super) fn ready(config: &Config) -> Result<(), DictateError> {
    let language = dictation_language(config);
    let installed = locate(SUPPORTED, &language)?;
    check_pack(&installed).map_err(|error| damaged(&installed, language, &error))
}

fn damaged(installed: &InstalledPack, language: String, error: &anyhow::Error) -> DictateError {
    tracing::warn!("speech pack {} is unusable: {error:#}", installed.pack.name);
    DictateError::LocalPackDamaged {
        pack: installed.pack.name,
        language,
    }
}

pub fn check_pack(installed: &InstalledPack) -> Result<()> {
    if verified().contains(&InstalledFiles::of(installed)?) {
        return Ok(());
    }
    load_installed(installed).map(drop)
}

fn load_installed(installed: &InstalledPack) -> Result<(InstalledFiles, engine::Models)> {
    let files = InstalledFiles::of(installed)?;
    ensure!(
        detector_intact(&installed.vad),
        "the voice detector does not match its pinned SHA-256"
    );
    let models = load_complete(&installed.pack, &installed.path, &installed.vad)?;
    let mut verified = verified();
    verified.retain(|known| known.0[0].0 != installed.path);
    verified.push(files.clone());
    Ok((files, models))
}

pub(super) async fn transcribe(config: &Config, samples: &[i16]) -> Result<String, DictateError> {
    let config = config.clone();
    let samples = samples.to_vec();
    one_at_a_time(move |cancelled| {
        let language = dictation_language(&config);
        let installed = locate(SUPPORTED, &language)?;
        let models = contained(|| cached_models(&installed))
            .map_err(|error| damaged(&installed, language.clone(), &error))?;
        let text = contained(|| recognize(&models, &language, &samples, cancelled))
            .inspect_err(|_| forget_loaded_models())
            .map_err(|error| DictateError::Transcription(error.to_string()))?;
        let mut loaded = loaded();
        loaded.uses += 1;
        Release(loaded.uses).schedule();
        Ok(text)
    })
    .await
}

async fn one_at_a_time<T: Send + 'static>(
    work: impl FnOnce(&AtomicBool) -> Result<T, DictateError> + Send + 'static,
) -> Result<T, DictateError> {
    let failed = |error: String| DictateError::Transcription(error);
    let permit = RECOGNITION
        .clone()
        .acquire_owned()
        .await
        .map_err(|error| failed(error.to_string()))?;
    let cancelled = Arc::new(AtomicBool::new(false));
    let _cancel = CancelOnDrop(cancelled.clone());
    super::voice_probe(move || {
        let _permit = permit;
        work(&cancelled)
    })
    .await
    .map_err(|error| failed(error.to_string()))?
}

fn contained<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(anyhow!("the local speech engine stopped unexpectedly")))
}

fn cached_models(installed: &InstalledPack) -> Result<Arc<engine::Models>> {
    let files = InstalledFiles::of(installed)?;
    if let Some((known, models)) = &loaded().models
        && *known == files
    {
        return Ok(models.clone());
    }
    forget_loaded_models();
    let (files, models) = load_installed(installed)?;
    let models = Arc::new(models);
    loaded().models = Some((files, models.clone()));
    Ok(models)
}

fn load_complete(pack: &Pack, path: &Path, vad: &Path) -> Result<engine::Models> {
    contained(|| {
        let mut models = engine::Models::load_file(path, vad)
            .map_err(|error| anyhow!("speech pack {} cannot be read ({error})", pack.name))?;
        models.set_threads(
            std::thread::available_parallelism()
                .map_or(1, |threads| threads.get().min(MAX_THREADS)),
        );
        let codes = models.langs();
        ensure!(
            pack.languages
                .iter()
                .all(|language| engine_code(&codes, language).is_some()),
            "speech pack {} does not contain its listed languages",
            pack.name
        );
        Ok(models)
    })
}

pub(super) fn verify_loads(pack: &Pack, path: &Path, vad: &Path) -> Result<()> {
    load_complete(pack, path, vad).map(drop)
}

fn engine_code<'a>(codes: &[&'a str], language: &str) -> Option<&'a str> {
    let normalized = |code: &str| normalize_language(code).unwrap_or_default();
    codes
        .iter()
        .find(|code| normalized(code) == language)
        .or_else(|| {
            codes
                .iter()
                .find(|code| base_language(&normalized(code)) == base_language(language))
        })
        .copied()
}

fn recognize(
    models: &engine::Models,
    language: &str,
    samples: &[i16],
    cancelled: &AtomicBool,
) -> Result<String> {
    let codes = models.langs();
    let code = engine_code(&codes, language)
        .with_context(|| format!("the speech pack does not contain {language}"))?;
    let mut recognition =
        engine::Transcription::new(models, code, BEAM).map_err(|error| anyhow!(error))?;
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
