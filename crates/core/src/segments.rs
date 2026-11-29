//! Trechos de estudo derivados dos pontos de pausa: `[0, p1), [p1, p2), …, [pn, duração)`.
//! O fim de um trecho é o início do próximo, então não há salto nem repetição acidental.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segments {
    /// `[0, p1, …, pn, duração]`, estritamente crescente.
    bounds: Vec<u64>,
    /// Onde cada trecho recomeça num replay: pouco antes da sua primeira fala, para não
    /// repetir silêncio, música ou a abertura do vídeo.
    replay_starts: Vec<u64>,
}

impl Segments {
    /// Pontos fora de `(0, duração)` e repetidos são descartados.
    pub fn new(pauses: impl IntoIterator<Item = u64>, duration_ms: u64) -> Self {
        let mut inner: Vec<u64> = pauses.into_iter().filter(|&p| p > 0 && p < duration_ms).collect();
        inner.sort_unstable();
        inner.dedup();
        let mut bounds = Vec::with_capacity(inner.len() + 2);
        bounds.push(0);
        bounds.extend(inner);
        bounds.push(duration_ms.max(1));
        let replay_starts = bounds[..bounds.len() - 1].to_vec();
        Self {
            bounds,
            replay_starts,
        }
    }

    /// Ajusta o ponto de replay de cada trecho para `lead_ms` antes da primeira fala que começa
    /// nele. `speech_starts` são inícios de fala em tempo de vídeo (offset já aplicado).
    pub fn with_speech_starts(mut self, speech_starts: impl IntoIterator<Item = u64>, lead_ms: u64) -> Self {
        let mut first_speech = vec![None::<u64>; self.len()];
        for start in speech_starts {
            let first = &mut first_speech[self.index_at(start)];
            *first = Some(first.map_or(start, |f| f.min(start)));
        }
        for (i, first) in first_speech.into_iter().enumerate() {
            if let Some(first) = first {
                self.replay_starts[i] = first.saturating_sub(lead_ms).max(self.start(i));
            }
        }
        self
    }

    pub fn replay_start(&self, i: usize) -> u64 {
        self.replay_starts[i]
    }

    pub fn len(&self) -> usize {
        self.bounds.len() - 1
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn start(&self, i: usize) -> u64 {
        self.bounds[i]
    }

    pub fn end(&self, i: usize) -> u64 {
        self.bounds[i + 1]
    }

    pub fn duration_ms(&self) -> u64 {
        *self.bounds.last().unwrap()
    }

    /// Pontos de pausa (sem o início e o fim do vídeo).
    pub fn pauses(&self) -> &[u64] {
        &self.bounds[1..self.bounds.len() - 1]
    }

    /// Trecho que contém `t` (o último, se `t` passar do fim).
    pub fn index_at(&self, t: u64) -> usize {
        (self.bounds.partition_point(|&b| b <= t) - 1).min(self.len() - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn particiona_o_video_inteiro() {
        let s = Segments::new([30_000, 10_000, 10_000, 0, 99_000], 60_000);
        assert_eq!(s.pauses(), [10_000, 30_000]);
        assert_eq!(s.len(), 3);
        assert_eq!(
            (s.start(0), s.end(0), s.start(2), s.end(2)),
            (0, 10_000, 30_000, 60_000)
        );
    }

    #[test]
    fn indice_por_tempo_com_inicio_inclusivo() {
        let s = Segments::new([10_000, 30_000], 60_000);
        assert_eq!(s.index_at(0), 0);
        assert_eq!(s.index_at(9_999), 0);
        assert_eq!(s.index_at(10_000), 1);
        assert_eq!(s.index_at(59_999), 2);
        assert_eq!(s.index_at(70_000), 2);
    }

    #[test]
    fn replay_comeca_pouco_antes_da_primeira_fala_do_trecho() {
        // Trecho 0 começa no início do vídeo, mas a primeira fala só vem aos 17,4 s.
        let s =
            Segments::new([25_500, 48_600], 60_000).with_speech_starts([30_800, 17_375, 28_400, 48_800], 500);
        assert_eq!(s.replay_start(0), 16_875);
        assert_eq!(s.replay_start(1), 27_900);
        // Fala logo no começo do trecho: não volta para antes do trecho.
        assert_eq!(s.replay_start(2), 48_600);
    }

    #[test]
    fn trecho_sem_fala_recomeca_no_proprio_inicio() {
        let s = Segments::new([10_000], 60_000).with_speech_starts([12_000], 500);
        assert_eq!((s.replay_start(0), s.replay_start(1)), (0, 11_500));
    }

    #[test]
    fn sem_pausas_e_um_trecho_so() {
        let s = Segments::new([], 60_000);
        assert_eq!((s.len(), s.index_at(5_000), s.end(0)), (1, 0, 60_000));
    }
}
