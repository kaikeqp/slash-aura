//! Qual(is) legenda(s) aparecem num instante do vídeo, considerando o offset da faixa.
//!
//! Legendas EN e PT são associadas só pelo tempo: cada faixa tem seu índice e seu offset.

use crate::types::Cue;

pub struct CueIndex {
    /// Ordenados por início (garantido pelo parser).
    cues: Vec<Cue>,
    /// Maior duração de um cue: limita quanto voltar na busca por cues longos ainda ativos.
    max_duration_ms: u64,
}

impl CueIndex {
    pub fn new(cues: Vec<Cue>) -> Self {
        let max_duration_ms = cues.iter().map(|c| c.end_ms - c.start_ms).max().unwrap_or(0);
        Self {
            cues,
            max_duration_ms,
        }
    }

    pub fn cues(&self) -> &[Cue] {
        &self.cues
    }

    /// Cues visíveis em `video_ms` (início inclusivo, fim exclusivo), em ordem de início.
    /// `offset_ms` positivo atrasa a legenda; negativo adianta.
    pub fn active(&self, video_ms: u64, offset_ms: i64) -> Vec<&Cue> {
        // Tempo equivalente na escala do arquivo de legenda.
        let t = video_ms as i64 - offset_ms;
        let after = self.cues.partition_point(|c| c.start_ms as i64 <= t);
        let earliest = t - self.max_duration_ms as i64;
        let mut active: Vec<&Cue> = self.cues[..after]
            .iter()
            .rev()
            .take_while(|c| c.start_ms as i64 >= earliest)
            .filter(|c| t < c.end_ms as i64)
            .collect();
        active.reverse();
        active
    }

    /// A fala que o usuário quer ouvir de novo ao pedir "última fala" em `video_ms`: a última fala
    /// já iniciada. Se ela começou há menos de `grace_ms`, o usuário quis a anterior.
    pub fn last_speech(&self, video_ms: u64, offset_ms: i64, grace_ms: u64) -> Option<&Cue> {
        let t = video_ms as i64 - offset_ms;
        let started = self.cues.partition_point(|c| c.start_ms as i64 <= t);
        let mut speech = self.cues[..started].iter().rev().filter(|c| !c.non_speech);
        let latest = speech.next()?;
        if t - (latest.start_ms as i64) < grace_ms as i64 {
            return speech.next().or(Some(latest));
        }
        Some(latest)
    }
}

/// Faixa de vídeo para repetir um cue com `margin_ms` de contexto de cada lado.
pub fn replay_range(cue: &Cue, offset_ms: i64, margin_ms: u64) -> (u64, u64) {
    let start = (cue.start_ms as i64 + offset_ms - margin_ms as i64).max(0) as u64;
    let end = (cue.end_ms as i64 + offset_ms + margin_ms as i64).max(0) as u64;
    (start, end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(seq: u32, start_ms: u64, end_ms: u64) -> Cue {
        Cue {
            seq,
            start_ms,
            end_ms,
            text: format!("c{seq}"),
            non_speech: false,
        }
    }

    fn seqs(index: &CueIndex, t: u64, offset: i64) -> Vec<u32> {
        index.active(t, offset).iter().map(|c| c.seq).collect()
    }

    #[test]
    fn limites_inclusivo_e_exclusivo() {
        let index = CueIndex::new(vec![cue(1, 1000, 2000), cue(2, 2000, 3000)]);
        assert_eq!(seqs(&index, 999, 0), Vec::<u32>::new());
        assert_eq!(seqs(&index, 1000, 0), [1]);
        assert_eq!(seqs(&index, 1999, 0), [1]);
        // Cues encostados: no instante da troca só o novo aparece.
        assert_eq!(seqs(&index, 2000, 0), [2]);
        assert_eq!(seqs(&index, 3000, 0), Vec::<u32>::new());
    }

    #[test]
    fn offset_positivo_atrasa_e_negativo_adianta() {
        let index = CueIndex::new(vec![cue(1, 1000, 2000)]);
        assert_eq!(seqs(&index, 1200, 500), Vec::<u32>::new());
        assert_eq!(seqs(&index, 1600, 500), [1]);
        assert_eq!(seqs(&index, 600, -500), [1]);
        assert_eq!(seqs(&index, 1600, -500), Vec::<u32>::new());
    }

    #[test]
    fn offset_negativo_maior_que_o_tempo_nao_quebra() {
        let index = CueIndex::new(vec![cue(1, 0, 2000)]);
        assert_eq!(seqs(&index, 0, 5000), Vec::<u32>::new());
        assert_eq!(seqs(&index, 0, -1000), [1]);
    }

    #[test]
    fn sobrepostos_aparecem_juntos_em_ordem_de_inicio() {
        // Um cue longo que começa antes e continua ativo depois de outros terminarem.
        let index = CueIndex::new(vec![cue(1, 0, 10_000), cue(2, 1000, 2000), cue(3, 5000, 6000)]);
        assert_eq!(seqs(&index, 1500, 0), [1, 2]);
        assert_eq!(seqs(&index, 3000, 0), [1]);
        assert_eq!(seqs(&index, 5500, 0), [1, 3]);
    }

    #[test]
    fn faixas_com_divisoes_diferentes_casam_pelo_tempo() {
        let en = CueIndex::new(vec![cue(1, 2000, 4200), cue(2, 4600, 7100)]);
        let pt = CueIndex::new(vec![cue(1, 2000, 7100)]);
        for t in [2500, 4400, 6000] {
            assert_eq!(seqs(&pt, t, 0), [1], "PT cobre {t} inteiro");
        }
        assert_eq!(seqs(&en, 4400, 0), Vec::<u32>::new());
    }

    #[test]
    fn ultima_fala_pula_efeitos_sonoros_e_respeita_a_tolerancia() {
        let mut music = cue(2, 3000, 4000);
        music.non_speech = true;
        let index = CueIndex::new(vec![cue(1, 1000, 2000), music, cue(3, 5000, 6000)]);
        let last = |t| index.last_speech(t, 0, 300).map(|c| c.seq);
        assert_eq!(last(500), None);
        assert_eq!(last(2500), Some(1));
        assert_eq!(last(3500), Some(1), "efeito sonoro não é fala");
        assert_eq!(
            last(5100),
            Some(1),
            "fala 3 acabou de começar: o usuário quis a anterior"
        );
        assert_eq!(last(5400), Some(3));
        assert_eq!(last(9000), Some(3));
        // Na primeira fala não há anterior: fica com ela mesma.
        assert_eq!(last(1100), Some(1));
        // Offset de +1 s: a fala 3 passa a começar em 6 s.
        assert_eq!(index.last_speech(5400, 1000, 300).map(|c| c.seq), Some(1));
    }

    #[test]
    fn faixa_de_repeticao_com_margem_e_offset() {
        let c = cue(1, 1000, 2000);
        assert_eq!(replay_range(&c, 0, 300), (700, 2300));
        assert_eq!(replay_range(&c, -900, 300), (0, 1400));
    }

    #[test]
    fn indice_vazio() {
        assert!(CueIndex::new(vec![]).active(1000, 0).is_empty());
    }
}
