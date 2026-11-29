//! Os SRTs de `fixtures/` precisam continuar válidos: são a base dos testes de ponta a ponta.

use aura_core::{encoding, srt};

fn load(name: &str) -> srt::ParsedSrt {
    let path = format!("{}/../../fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let decoded = encoding::decode(&std::fs::read(path).unwrap());
    srt::parse(&decoded.text).unwrap()
}

#[test]
fn fixtures_en_e_pt_sao_validos_e_agrupam_falas_de_forma_diferente() {
    let en = load("sample_en.srt");
    let pt = load("sample_pt.srt");
    assert!(en.warnings.is_empty() && pt.warnings.is_empty());
    assert_eq!((en.cues.len(), pt.cues.len()), (24, 16));
    assert_eq!(en.cues.iter().filter(|c| c.non_speech).count(), 2);
    // Os dois cobrem o mesmo intervalo de tempo, mesmo com divisões diferentes.
    assert_eq!(
        en.cues.first().unwrap().start_ms,
        pt.cues.first().unwrap().start_ms
    );
    assert_eq!(en.cues.last().unwrap().end_ms, pt.cues.last().unwrap().end_ms);
}
