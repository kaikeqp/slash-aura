//! Invariantes da segmentação para legendas arbitrárias (sobreposição, lacunas zero, textos variados).

use aura_core::{
    segmentation::{SegmentationParams, Strategy as Seg, plan},
    types::Cue,
};
use proptest::prelude::*;

const TEXTS: [&str; 6] = ["Hello.", "and then", "Really?", "Wait...", "so,", "[music]"];

fn cues_strategy() -> impl Strategy<Value = Vec<Cue>> {
    // (passo desde o início anterior, duração, texto): passos menores que a duração geram sobreposição.
    prop::collection::vec((0u64..8_000, 300u64..6_000, 0usize..TEXTS.len()), 0..120).prop_map(|items| {
        let mut start = 500;
        items
            .into_iter()
            .enumerate()
            .map(|(i, (step, len, text))| {
                start += step;
                Cue {
                    seq: i as u32 + 1,
                    start_ms: start,
                    end_ms: start + len,
                    text: TEXTS[text].into(),
                    non_speech: TEXTS[text].starts_with('['),
                }
            })
            .collect()
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn pausas_respeitam_as_invariantes(cues in cues_strategy(), extra_ms in 0u64..300_000, scored in any::<bool>()) {
        let params = SegmentationParams::default();
        let strategy = if scored { Seg::Scored } else { Seg::GapOnly };
        let duration = cues.iter().map(|c| c.end_ms).max().unwrap_or(0) + extra_ms + 1;
        let chosen = plan(&cues, 0, duration, strategy, &params);

        let mut last = 0;
        for pause in &chosen {
            // Dentro do vídeo, em ordem, e nenhum trecho (exceto o último) menor que o mínimo.
            prop_assert!(pause.at_ms > 0 && pause.at_ms < duration);
            prop_assert!(pause.at_ms - last >= params.min_segment_ms, "trecho curto: {} -> {}", last, pause.at_ms);
            // Fala suficiente para valer a pergunta.
            let speech: u64 = cues.iter().filter(|c| !c.non_speech)
                .map(|c| c.end_ms.min(pause.at_ms).saturating_sub(c.start_ms.max(last)))
                .sum();
            prop_assert!(speech >= params.min_speech_ms, "pouca fala ({} ms) em {}..{}", speech, last, pause.at_ms);
            // Nunca no meio de uma fala.
            for cue in cues.iter().filter(|c| !c.non_speech) {
                prop_assert!(!(cue.start_ms < pause.at_ms && pause.at_ms < cue.end_ms),
                    "pausa em {} dentro da fala {}..{}", pause.at_ms, cue.start_ms, cue.end_ms);
            }
            last = pause.at_ms;
        }
    }
}
