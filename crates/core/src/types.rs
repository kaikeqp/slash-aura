use serde::{Deserialize, Serialize};

/// Idioma de uma faixa de legenda.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Lang {
    #[serde(rename = "en")]
    En,
    #[serde(rename = "pt-BR")]
    PtBr,
}

/// Uma legenda já normalizada. Tempos em ms, início inclusivo e fim exclusivo, sem offset aplicado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cue {
    /// Posição (1..) depois de ordenar por início.
    pub seq: u32,
    pub start_ms: u64,
    pub end_ms: u64,
    /// Texto sem tags; várias linhas separadas por `\n`.
    pub text: String,
    /// Efeito sonoro ou música (`[music]`, `(laughs)`, `♪ ... ♪`): exibido, mas não conta como fala.
    pub non_speech: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_serializa_com_codigos_do_manifest() {
        assert_eq!(serde_json::to_string(&Lang::En).unwrap(), "\"en\"");
        assert_eq!(serde_json::to_string(&Lang::PtBr).unwrap(), "\"pt-BR\"");
    }
}
