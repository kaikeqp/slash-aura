//! Diagnóstico de um SRT real: `cargo run -p aura-core --example inspect_srt -- arquivo.srt`.
//! Mostra codificação, avisos, contagem de cues e a distribuição das lacunas entre falas,
//! que é o principal sinal da segmentação.

use aura_core::{encoding, srt};

/// Rótulo e teste de uma faixa de lacuna.
type Bucket = (&'static str, fn(i64) -> bool);

fn main() {
    let path = std::env::args().nth(1).expect("uso: inspect_srt <arquivo.srt>");
    let decoded = encoding::decode(&std::fs::read(&path).expect("não consegui ler o arquivo"));
    println!(
        "{path}\n  codificação: {} (erros: {})",
        decoded.encoding, decoded.had_errors
    );
    let parsed = match srt::parse(&decoded.text) {
        Ok(p) => p,
        Err(e) => return println!("  ERRO: {e}"),
    };
    for w in &parsed.warnings {
        println!("  aviso: {w}");
    }
    let cues = &parsed.cues;
    let speech: Vec<_> = cues.iter().filter(|c| !c.non_speech).collect();
    println!(
        "  cues: {} (fala: {}, não fala: {}), de {} a {}",
        cues.len(),
        speech.len(),
        cues.len() - speech.len(),
        fmt_ms(cues[0].start_ms),
        fmt_ms(cues.last().unwrap().end_ms)
    );
    for c in cues.iter().filter(|c| c.non_speech) {
        println!("    não fala @ {}: {:?}", fmt_ms(c.start_ms), c.text);
    }

    let gaps: Vec<i64> = speech
        .windows(2)
        .map(|w| w[1].start_ms as i64 - w[0].end_ms as i64)
        .collect();
    let buckets: [Bucket; 6] = [
        ("sobreposição (<0)", |g| g < 0),
        ("encostados (0)", |g| g == 0),
        ("1–299 ms", |g| (1..300).contains(&g)),
        ("300–699 ms", |g| (300..700).contains(&g)),
        ("700–1499 ms", |g| (700..1500).contains(&g)),
        ("≥ 1500 ms", |g| g >= 1500),
    ];
    println!("  lacunas entre falas consecutivas ({}):", gaps.len());
    for (label, test) in buckets {
        let n = gaps.iter().filter(|&&g| test(g)).count();
        println!(
            "    {label:<18} {n:>4}  {}",
            "█".repeat(n * 40 / gaps.len().max(1))
        );
    }
}

fn fmt_ms(ms: u64) -> String {
    format!("{:02}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}
