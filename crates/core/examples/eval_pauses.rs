//! Relatório de segmentação para revisão humana:
//! `cargo run -p aura-core --example eval_pauses -- legenda_en.srt <duração_em_s> [--freq menos|normal|mais] [--voices vozes.json] [--csv saida.csv]`

use aura_core::{
    segmentation::{
        Candidate, PauseFrequency, Reason, SegmentationParams, Strategy, VoiceSimilarity, plan_with_voices,
    },
    srt,
    types::Cue,
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, duration_s, rest @ ..] = args.as_slice() else {
        panic!(
            "uso: eval_pauses <legenda_en.srt> <duração_em_s> [--freq menos|normal|mais] [--voices vozes.json] [--csv saida.csv]"
        );
    };
    let duration_ms = (duration_s.parse::<f64>().expect("duração inválida") * 1000.0) as u64;
    let option = |name: &str| rest.iter().position(|a| a == name).and_then(|i| rest.get(i + 1));
    let csv_path = option("--csv");
    let frequency = match option("--freq").map(String::as_str) {
        Some("menos") => PauseFrequency::Fewer,
        Some("mais") => PauseFrequency::More,
        _ => PauseFrequency::Normal,
    };
    // JSON de VoiceSimilarity, gerado pelo exemplo `voice_report` da crate analysis.
    let voices: VoiceSimilarity = option("--voices")
        .map(|file| {
            serde_json::from_slice(&std::fs::read(file).expect("arquivo de vozes")).expect("JSON de vozes")
        })
        .unwrap_or_default();
    println!(
        "frequência: {frequency:?} · vozes: {} falas analisadas",
        voices.0.len()
    );
    let loaded = srt::load(&std::fs::read(path).expect("não consegui ler a legenda")).expect("SRT inválido");
    let cues = loaded.cues;
    let params = SegmentationParams::for_frequency(frequency);
    let mut csv = String::from("estrategia,pausa_ms,pausa,trecho_s,score,motivos,fala_antes,fala_depois\n");

    for strategy in [Strategy::GapOnly, Strategy::Scored] {
        let chosen = plan_with_voices(&cues, 0, duration_ms, strategy, &params, &voices);
        let mut lengths: Vec<f64> = Vec::new();
        let mut last = 0;
        for c in &chosen {
            lengths.push((c.at_ms - last) as f64 / 1000.0);
            last = c.at_ms;
        }
        let mut sorted = lengths.clone();
        sorted.sort_by(f64::total_cmp);
        println!("\n=== {strategy:?}: {} pausas ===", chosen.len());
        if let (Some(min), Some(max)) = (sorted.first(), sorted.last()) {
            println!(
                "trechos: mín {min:.1}s · mediana {:.1}s · média {:.1}s · máx {max:.1}s",
                sorted[sorted.len() / 2],
                sorted.iter().sum::<f64>() / sorted.len() as f64
            );
        }
        for (c, len) in chosen.iter().zip(&lengths) {
            let (before, after) = context(&cues, c);
            println!(
                "{} (+{len:>4.1}s) score {:>5.1} [{}]\n    … {before}\n    ▶ {after}",
                clock(c.at_ms),
                c.score,
                reasons(c)
            );
            csv.push_str(&format!(
                "{strategy:?},{},{},{len:.1},{:.1},\"{}\",\"{}\",\"{}\"\n",
                c.at_ms,
                clock(c.at_ms),
                c.score,
                reasons(c),
                before.replace('"', "'"),
                after.replace('"', "'")
            ));
        }
    }
    if let Some(file) = csv_path {
        std::fs::write(file, csv).expect("não consegui gravar o CSV");
        println!("\nCSV gravado em {file}");
    }
}

fn context(cues: &[Cue], c: &Candidate) -> (String, String) {
    let i = cues.iter().position(|cue| cue.seq == c.after_cue_seq).unwrap();
    let flat = |cue: Option<&Cue>| cue.map_or("(fim)".into(), |cue| cue.text.replace('\n', " / "));
    (
        flat(cues.get(i)),
        flat(cues[i + 1..].iter().find(|cue| !cue.non_speech)),
    )
}

fn reasons(c: &Candidate) -> String {
    c.reasons
        .iter()
        .map(|r| match r {
            Reason::Gap { ms } => format!("lacuna {ms}ms"),
            Reason::TerminalPunctuation => "pontuação final".into(),
            Reason::TrailingOff => "reticências".into(),
            Reason::OpenEnding => "frase aberta".into(),
            Reason::ContinuationNext => "continua na próxima".into(),
            Reason::NonSpeechBreak => "pausa sonora".into(),
            Reason::EndOfDialogue => "fim do diálogo".into(),
            Reason::VoiceChange { similarity } => format!("troca de voz ({similarity:.2})"),
            Reason::SameVoice { similarity } => format!("mesma voz ({similarity:.2})"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn clock(ms: u64) -> String {
    format!("{:02}:{:02}.{:01}", ms / 60_000, ms / 1000 % 60, ms % 1000 / 100)
}
