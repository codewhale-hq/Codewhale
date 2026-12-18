use super::*;
use codewhale_config::voice::{AsrBackend, TtsBackend};

#[test]
fn profile_voice_layers_only_the_fields_it_sets() {
    let text = "[voice]\ntts = 'os'\ntts_voice = 'Samantha'\n[profiles.work.voice]\nasr = 'groq'\n";
    let voice = Config::from_saved_document(text, Some("work"))
        .unwrap()
        .voice
        .expect("layered voice");
    assert_eq!(voice.tts, Some(TtsBackend::Os));
    assert_eq!(voice.tts_voice.as_deref(), Some("Samantha"));
    assert_eq!(voice.asr, Some(AsrBackend::Groq));

    let text =
        "[voice]\ntts = 'os'\ntts_voice = 'Samantha'\n[profiles.work.voice]\ntts = 'deepseek'\n";
    let voice = Config::from_saved_document(text, Some("work"))
        .unwrap()
        .voice
        .expect("layered voice");
    assert_eq!(voice.tts, Some(TtsBackend::Deepseek));
    assert_eq!(voice.tts_voice, None);
}
