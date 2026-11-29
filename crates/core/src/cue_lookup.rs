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
    fn indice_vazio() {
        assert!(CueIndex::new(vec![]).active(1000, 0).is_empty());
    }
}
