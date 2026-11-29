//! Escolha dos pontos de pausa contextuais a partir da legenda inglesa.
//!
//! 1. Candidatos: fronteiras entre falas consecutivas (nunca dentro de uma fala, nem quando
//!    cues se sobrepõem). O corte fica dentro da lacuna, um pouco depois do fim da fala.
//! 2. Pontuação por candidato: lacuna e, na estratégia `Scored`, sinais do texto.
//! 3. Seleção global por programação dinâmica: maximiza `Σ (pontuação − custo da pausa)` menos
//!    penalidades de duração dos trechos. Assim uma pausa só entra se valer a interrupção, e um
//!    trecho longo demais força o "menor prejuízo" sem nunca cortar no meio de uma fala.
//!
//! Todos os números estão em `SegmentationParams` e são hipóteses a calibrar (PRD §5.2).

use serde::{Deserialize, Serialize};

use crate::types::Cue;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Strategy {
    /// Só a lacuna até a próxima fala (linha de base para comparação).
    GapOnly,
    /// Lacuna + pontuação final + continuação na próxima fala + pausa sonora.
    Scored,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SegmentationParams {
    /// Trecho mais curto permitido, em tempo de relógio (exceto o último, que termina no fim do vídeo).
    pub min_segment_ms: u64,
    // Os limites abaixo medem *fala* dentro do trecho, não tempo de relógio: silêncio, música e
    // créditos não cansam o ouvido; um diálogo denso cansa rápido.
    /// Menos fala que isso não justifica perguntar "entendeu?" (proibido, exceto no último trecho).
    pub min_speech_ms: u64,
    /// Abaixo disso, penalidade leve: perguntas frequentes demais cansam.
    pub short_speech_ms: u64,
    /// Até aqui o trecho tem fala confortável, sem penalidade.
    pub comfort_speech_ms: u64,
    /// Máximo "suave" de fala: a penalidade cresce rápido depois dele, mas não é proibido.
    pub soft_max_speech_ms: u64,
    /// Custo fixo de interromper o vídeo: uma pausa só entra se sua pontuação superar isso.
    pub pause_cost: f64,
    /// O corte fica em `fim da fala + min(lacuna/2, isto)`.
    pub cut_margin_cap_ms: u64,
    /// Lacuna a partir da qual o sinal de lacuna satura.
    pub gap_saturation_ms: u64,
    pub gap_weight: f64,
    pub terminal_punctuation: f64,
    pub trailing_off: f64,
    pub open_ending: f64,
    pub continuation_next: f64,
    pub non_speech_break: f64,
}

impl Default for SegmentationParams {
    fn default() -> Self {
        Self {
            min_segment_ms: 8_000,
            min_speech_ms: 3_000,
            short_speech_ms: 6_000,
            comfort_speech_ms: 20_000,
            soft_max_speech_ms: 35_000,
            pause_cost: 25.0,
            cut_margin_cap_ms: 400,
            gap_saturation_ms: 3_000,
            gap_weight: 40.0,
            terminal_punctuation: 20.0,
            trailing_off: -10.0,
            open_ending: -20.0,
            continuation_next: -25.0,
            non_speech_break: 10.0,
        }
    }
}

/// Preferência do usuário: quantas vezes o app pergunta "entendeu?".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PauseFrequency {
    Fewer,
    Normal,
    More,
}

impl SegmentationParams {
    /// Perfis prontos: mudam o quanto de fala cabe confortavelmente num trecho e o custo de pausar.
    pub fn for_frequency(frequency: PauseFrequency) -> Self {
        let base = Self::default();
        match frequency {
            PauseFrequency::Normal => base,
            PauseFrequency::More => Self {
                short_speech_ms: 4_000,
                comfort_speech_ms: 10_000,
                soft_max_speech_ms: 20_000,
                pause_cost: 15.0,
                ..base
            },
            PauseFrequency::Fewer => Self {
                comfort_speech_ms: 35_000,
                soft_max_speech_ms: 55_000,
                pause_cost: 35.0,
                ..base
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Reason {
    /// Lacuna (ms) até a próxima fala.
    Gap { ms: u64 },
    /// Termina em `.`, `?` ou `!`.
    TerminalPunctuation,
    /// Termina em reticências: a fala pode continuar.
    TrailingOff,
    /// Termina em vírgula, dois-pontos, travessão ou sem pontuação.
    OpenEnding,
    /// A próxima fala começa com minúscula ou reticências: é a mesma frase.
    ContinuationNext,
    /// Há efeito sonoro/música preenchendo a lacuna.
    NonSpeechBreak,
    /// Última fala do vídeo.
    EndOfDialogue,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    /// Onde o vídeo pausa (tempo da legenda + offset da faixa).
    pub at_ms: u64,
    /// `seq` da última fala antes do corte.
    pub after_cue_seq: u32,
    pub score: f64,
    pub reasons: Vec<Reason>,
}

/// Todos os candidatos pontuados, em ordem de tempo (útil para inspeção e para a UI de edição).
pub fn candidates(
    cues: &[Cue],
    offset_ms: i64,
    duration_ms: u64,
    strategy: Strategy,
    params: &SegmentationParams,
) -> Vec<Candidate> {
    let speech: Vec<&Cue> = cues.iter().filter(|c| !c.non_speech).collect();
    let mut out = Vec::new();
    // Fim mais tardio entre as falas até aqui: um cue longo sobreposto mantém a fala "aberta".
    let mut speech_end = 0u64;
    for (i, cue) in speech.iter().enumerate() {
        speech_end = speech_end.max(cue.end_ms);
        let next = speech.get(i + 1);
        let next_start = next.map_or_else(|| duration_ms.saturating_add_signed(-offset_ms), |n| n.start_ms);
        if next_start < speech_end {
            continue; // fala sobreposta atravessa a fronteira
        }
        let gap = next_start - speech_end;
        let cut = speech_end + (gap / 2).min(params.cut_margin_cap_ms);
        let Some(at_ms) = cut.checked_add_signed(offset_ms) else {
            continue;
        };
        if at_ms == 0 || at_ms >= duration_ms {
            continue;
        }

        let mut reasons = vec![Reason::Gap { ms: gap }];
        let mut score =
            params.gap_weight * gap.min(params.gap_saturation_ms) as f64 / params.gap_saturation_ms as f64;
        if next.is_none() {
            reasons.push(Reason::EndOfDialogue);
        }
        if strategy == Strategy::Scored {
            let mut add = |reason: Reason, weight: f64| {
                score += weight;
                reasons.push(reason);
            };
            match ending(&cue.text) {
                Ending::Terminal => add(Reason::TerminalPunctuation, params.terminal_punctuation),
                Ending::TrailingOff => add(Reason::TrailingOff, params.trailing_off),
                Ending::Open => add(Reason::OpenEnding, params.open_ending),
            }
            if next.is_some_and(|n| continues_sentence(&n.text)) {
                add(Reason::ContinuationNext, params.continuation_next);
            }
            let fills_gap = cues
                .iter()
                .any(|c| c.non_speech && c.start_ms < next_start && c.end_ms > speech_end && gap >= 1_500);
            if fills_gap {
                add(Reason::NonSpeechBreak, params.non_speech_break);
            }
        }
        out.push(Candidate {
            at_ms,
            after_cue_seq: cue.seq,
            score,
            reasons,
        });
    }
    out
}

/// Pontos de pausa escolhidos, em ordem. O fim do vídeo é implícito (não aparece na lista).
pub fn plan(
    cues: &[Cue],
    offset_ms: i64,
    duration_ms: u64,
    strategy: Strategy,
    params: &SegmentationParams,
) -> Vec<Candidate> {
    let candidates = candidates(cues, offset_ms, duration_ms, strategy, params);
    // Nós: 0 = início do vídeo, 1..=n = candidatos, n+1 = fim do vídeo.
    let n = candidates.len();
    let at = |k: usize| match k {
        0 => 0,
        k if k == n + 1 => duration_ms,
        k => candidates[k - 1].at_ms,
    };
    // Fala acumulada antes de cada nó. Cortes nunca caem dentro de uma fala, então a fala de um
    // trecho é a diferença entre os acumulados das suas pontas.
    let speech: Vec<(u64, u64)> = cues
        .iter()
        .filter(|c| !c.non_speech)
        .map(|c| {
            (
                c.start_ms.saturating_add_signed(offset_ms),
                c.end_ms.saturating_add_signed(offset_ms),
            )
        })
        .collect();
    let speech_before: Vec<u64> = (0..=n + 1)
        .map(|k| {
            let t = at(k);
            speech.iter().map(|&(s, e)| e.min(t).saturating_sub(s)).sum()
        })
        .collect();

    let mut best = vec![f64::NEG_INFINITY; n + 2];
    let mut prev = vec![0usize; n + 2];
    best[0] = 0.0;
    for j in 1..=n + 1 {
        let is_final = j == n + 1;
        let gain = if is_final {
            0.0
        } else {
            candidates[j - 1].score - params.pause_cost
        };
        for i in 0..j {
            if best[i] == f64::NEG_INFINITY {
                continue;
            }
            let len = at(j) - at(i);
            let speech_ms = speech_before[j] - speech_before[i];
            let Some(penalty) = length_penalty(len, speech_ms, is_final, params) else {
                continue;
            };
            let value = best[i] + gain - penalty;
            if value > best[j] {
                best[j] = value;
                prev[j] = i;
            }
        }
    }

    let mut chosen = Vec::new();
    let mut k = prev[n + 1];
    while k != 0 {
        chosen.push(candidates[k - 1].clone());
        k = prev[k];
    }
    chosen.reverse();
    chosen
}

/// `None` = proibido. O último trecho pode ser curto ou quase sem fala (o vídeo acaba ali).
fn length_penalty(len: u64, speech_ms: u64, is_final: bool, p: &SegmentationParams) -> Option<f64> {
    if !is_final && (len < p.min_segment_ms || speech_ms < p.min_speech_ms) {
        return None;
    }
    let secs = |ms: u64| ms as f64 / 1000.0;
    Some(if speech_ms < p.short_speech_ms {
        if is_final {
            0.0
        } else {
            10.0 * secs(p.short_speech_ms - speech_ms) / secs(p.short_speech_ms - p.min_speech_ms)
        }
    } else if speech_ms <= p.comfort_speech_ms {
        0.0
    } else if speech_ms <= p.soft_max_speech_ms {
        let x = secs(speech_ms - p.comfort_speech_ms) / secs(p.soft_max_speech_ms - p.comfort_speech_ms);
        40.0 * x * x
    } else {
        // Inclinação forte: mais barato pagar uma pausa ruim do que um trecho gigante.
        40.0 + 6.0 * secs(speech_ms - p.soft_max_speech_ms)
    })
}

enum Ending {
    Terminal,
    TrailingOff,
    Open,
}

fn ending(text: &str) -> Ending {
    let trimmed = text.trim_end_matches(|c: char| c.is_whitespace() || "\"'”’)]".contains(c));
    if trimmed.ends_with("...") || trimmed.ends_with('…') {
        Ending::TrailingOff
    } else if trimmed.ends_with(['.', '?', '!']) {
        Ending::Terminal
    } else {
        Ending::Open
    }
}

fn continues_sentence(text: &str) -> bool {
    let start = text.trim_start_matches(|c: char| c.is_whitespace() || "\"'“‘-–—".contains(c));
    start.starts_with("...") || start.starts_with('…') || start.chars().next().is_some_and(char::is_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech(seq: u32, start_s: f64, end_s: f64, text: &str) -> Cue {
        Cue {
            seq,
            start_ms: (start_s * 1000.0) as u64,
            end_ms: (end_s * 1000.0) as u64,
            text: text.into(),
            non_speech: false,
        }
    }

    fn params() -> SegmentationParams {
        SegmentationParams::default()
    }

    #[test]
    fn corte_fica_dentro_da_lacuna_com_margem_limitada() {
        let cues = [
            speech(1, 1.0, 2.0, "Hi."),
            speech(2, 2.4, 3.0, "Yo."),
            speech(3, 10.0, 11.0, "Ok."),
        ];
        let c = candidates(&cues, 0, 20_000, Strategy::GapOnly, &params());
        assert_eq!(
            c.iter().map(|c| c.at_ms).collect::<Vec<_>>(),
            [2_200, 3_400, 11_400]
        );
    }

    #[test]
    fn sobreposicao_nao_gera_candidato() {
        // O cue 1 vai até 5 s e engloba o cue 2: não há fronteira livre entre eles.
        let cues = [
            speech(1, 0.0, 5.0, "Long."),
            speech(2, 1.0, 2.0, "Short."),
            speech(3, 4.0, 6.0, "Again."),
        ];
        let c = candidates(&cues, 0, 20_000, Strategy::GapOnly, &params());
        assert_eq!(c.iter().map(|c| c.after_cue_seq).collect::<Vec<_>>(), [3]);
    }

    #[test]
    fn efeito_sonoro_nao_conta_como_fala_e_reforca_a_pausa() {
        let mut music = speech(2, 3.0, 8.0, "♪ la la ♪");
        music.non_speech = true;
        let cues = [speech(1, 1.0, 2.0, "Hi."), music, speech(3, 9.0, 10.0, "Back.")];
        let c = candidates(&cues, 0, 20_000, Strategy::Scored, &params());
        assert_eq!(c[0].after_cue_seq, 1);
        assert!(c[0].reasons.contains(&Reason::NonSpeechBreak));
    }

    #[test]
    fn sinais_de_texto_na_estrategia_scored() {
        let cues = [
            speech(1, 0.0, 1.0, "So, did you bring the notes"),
            speech(2, 2.0, 3.0, "from yesterday?"),
            speech(3, 4.0, 5.0, "Maybe..."),
            speech(4, 6.0, 7.0, "<- não importa"),
        ];
        let c = candidates(&cues, 0, 20_000, Strategy::Scored, &params());
        assert!(
            c[0].reasons.contains(&Reason::OpenEnding) && c[0].reasons.contains(&Reason::ContinuationNext)
        );
        assert!(c[1].reasons.contains(&Reason::TerminalPunctuation));
        assert!(c[2].reasons.contains(&Reason::TrailingOff));
        assert!(c[1].score > c[0].score);
    }

    #[test]
    fn offset_desloca_os_cortes() {
        let cues = [speech(1, 1.0, 2.0, "Hi."), speech(2, 5.0, 6.0, "Yo.")];
        let base = candidates(&cues, 0, 20_000, Strategy::GapOnly, &params());
        let shifted = candidates(&cues, 1_500, 20_000, Strategy::GapOnly, &params());
        assert_eq!(shifted[0].at_ms, base[0].at_ms + 1_500);
    }

    /// Diálogo sintético: fala contínua com lacunas boas a cada ~20 s.
    fn dialogue() -> Vec<Cue> {
        let mut cues = Vec::new();
        let mut t = 2.0;
        for block in 0..6 {
            for line in 0..6 {
                let seq = cues.len() as u32 + 1;
                let text = if line == 5 { "Done." } else { "and then" };
                cues.push(speech(seq, t, t + 3.0, text));
                t += 3.0; // encostados dentro do bloco
            }
            t += if block % 2 == 0 { 2.5 } else { 1.0 };
        }
        cues
    }

    #[test]
    fn escolhe_as_lacunas_boas_e_respeita_limites() {
        let cues = dialogue();
        let duration = 130_000;
        let chosen = plan(&cues, 0, duration, Strategy::Scored, &params());
        assert!(!chosen.is_empty());
        let mut last = 0;
        for c in &chosen {
            assert!(
                c.at_ms - last >= params().min_segment_ms,
                "trecho curto antes de {}",
                c.at_ms
            );
            assert!(c.reasons.contains(&Reason::TerminalPunctuation));
            last = c.at_ms;
        }
    }

    #[test]
    fn sem_candidatos_bons_corta_no_menor_prejuizo_para_nao_estourar_o_maximo() {
        // 3 min de fala encostada, sem pontuação: nenhum candidato vale a pausa por si só.
        let cues: Vec<Cue> = (0..60)
            .map(|i| speech(i + 1, i as f64 * 3.0, i as f64 * 3.0 + 3.0, "and"))
            .collect();
        let chosen = plan(&cues, 0, 185_000, Strategy::Scored, &params());
        assert!(
            !chosen.is_empty(),
            "um trecho de 3 min precisa de pelo menos um corte"
        );
        let mut last = 0;
        // Até o fim da última fala (180 s); o corte final pode cair logo depois dela.
        for c in chosen.iter().map(|c| c.at_ms).chain([180_000]) {
            let len = c.saturating_sub(last);
            // Aqui tudo é fala, então tempo de relógio = tempo de fala.
            assert!(len <= params().soft_max_speech_ms, "trecho de {len} ms");
            last = c;
        }
    }

    #[test]
    fn dialogo_denso_sem_lacunas_e_dividido_mesmo_assim() {
        // Como em Sprite Fright 0:25–1:06: ~40 s de falas encostadas, todas terminando em ponto.
        let mut cues: Vec<Cue> = (0..10)
            .map(|i| speech(i + 1, 25.0 + i as f64 * 4.0, 29.0 + i as f64 * 4.0, "Sentence."))
            .collect();
        cues.insert(0, speech(100, 10.0, 22.0, "Intro."));
        let chosen = plan(&cues, 0, 120_000, Strategy::Scored, &params());
        let inside = chosen
            .iter()
            .filter(|c| c.at_ms > 25_500 && c.at_ms < 65_000)
            .count();
        assert!(
            inside >= 1,
            "40 s de fala contínua precisam de pelo menos uma pausa: {chosen:?}"
        );
    }

    #[test]
    fn trecho_quase_sem_fala_nao_gera_pergunta() {
        // Como em 1:20–1:29: depois de uma boa pausa, só um "Gross!" de 1,6 s antes da próxima lacuna.
        let cues = [
            speech(1, 60.0, 80.2, "Oh. Oh, dear."),
            speech(2, 87.3, 88.9, "Gross!"),
            speech(3, 90.8, 105.0, "We're supposed to be studying nature."),
        ];
        let chosen = plan(&cues, 0, 200_000, Strategy::Scored, &params());
        assert!(
            !chosen.iter().any(|c| c.after_cue_seq == 2) || !chosen.iter().any(|c| c.after_cue_seq == 1),
            "não pode haver um trecho só com o \"Gross!\": {chosen:?}"
        );
    }

    #[test]
    fn creditos_sem_fala_no_fim_nao_sao_penalizados() {
        let cues = [speech(1, 1.0, 9.0, "Hello there."), speech(2, 10.0, 20.0, "Bye.")];
        // 5 min de créditos depois da última fala.
        let chosen = plan(&cues, 0, 320_000, Strategy::Scored, &params());
        // A última pausa é logo depois da última fala; nenhum corte dentro dos créditos.
        let last = chosen.last().unwrap();
        assert!(last.reasons.contains(&Reason::EndOfDialogue));
        assert!(last.at_ms < 21_000);
    }

    #[test]
    fn perfil_de_frequencia_muda_a_quantidade_de_pausas() {
        // 4 min de diálogo encostado, com ponto final em toda fala.
        let cues: Vec<Cue> = (0..60)
            .map(|i| speech(i + 1, 5.0 + i as f64 * 4.0, 9.0 + i as f64 * 4.0, "Sentence."))
            .collect();
        let count = |f| {
            plan(
                &cues,
                0,
                260_000,
                Strategy::Scored,
                &SegmentationParams::for_frequency(f),
            )
            .len()
        };
        let (fewer, normal, more) = (
            count(PauseFrequency::Fewer),
            count(PauseFrequency::Normal),
            count(PauseFrequency::More),
        );
        assert!(
            fewer < normal && normal < more,
            "menos {fewer}, normal {normal}, mais {more}"
        );
    }

    #[test]
    fn sem_falas_nao_ha_pausas() {
        assert!(plan(&[], 0, 60_000, Strategy::Scored, &params()).is_empty());
    }
}
