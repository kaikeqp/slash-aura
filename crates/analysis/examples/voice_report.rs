//! Semelhança de voz por fala, para calibrar a segmentação:
//! `cargo run --release -p analysis --example voice_report -- video legenda_en.srt <dir_modelos> [--json vozes.json]`
//! O JSON pode ser passado ao `eval_pauses --voices`.

use std::path::Path;

use analysis::{VoiceAnalyzer, VoiceModels, load_audio};
use aura_core::srt;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [video, subtitles, models, rest @ ..] = args.as_slice() else {
        panic!("uso: voice_report <vídeo> <legenda_en.srt> <dir_modelos> [--json vozes.json]");
    };
    let cues = srt::load(&std::fs::read(subtitles).expect("legenda"))
        .expect("SRT inválido")
        .cues;
    let started = std::time::Instant::now();
    let audio = load_audio(Path::new(video)).unwrap_or_else(|e| panic!("{e}"));
    let decoded = started.elapsed();
    let analyzer =
        VoiceAnalyzer::new(&VoiceModels::in_dir(Path::new(models))).unwrap_or_else(|e| panic!("{e}"));
    let voices = analyzer.similarity(&audio, &cues, 0);
    eprintln!(
        "áudio: {:.1}s · análise: {:.1}s · {} falas com semelhança",
        decoded.as_secs_f32(),
        (started.elapsed() - decoded).as_secs_f32(),
        voices.0.len()
    );

    println!("início  semelhança  texto");
    for cue in cues.iter().filter(|c| !c.non_speech) {
        let sim = voices
            .0
            .get(&cue.seq)
            .map_or("   —  ".into(), |s| format!("{s:>6.2}"));
        println!(
            "{:>6.1}  {sim}      {}",
            cue.start_ms as f32 / 1000.0,
            cue.text.replace('\n', " / ")
        );
    }
    if let [flag, file] = rest
        && flag == "--json"
    {
        std::fs::write(file, serde_json::to_vec_pretty(&voices).unwrap()).expect("gravar JSON");
        eprintln!("JSON gravado em {file}");
    }
}
