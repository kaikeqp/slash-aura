//! Parser tolerante de SRT.
//!
//! Cada linha de tempo (`HH:MM:SS,mmm --> HH:MM:SS,mmm`) abre um cue; o texto vai até a próxima
//! linha de tempo, descontando o número de índice que a precede. Assim não dependemos de linhas em
//! branco entre blocos nem da numeração estar correta.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::types::Cue;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SrtWarning {
    InvalidTimestamp { line: usize },
    EndNotAfterStart { line: usize },
    EmptyText { line: usize },
    OutOfOrder,
}

impl fmt::Display for SrtWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTimestamp { line } => write!(f, "linha {line}: tempo inválido, legenda ignorada"),
            Self::EndNotAfterStart { line } => {
                write!(f, "linha {line}: a legenda termina antes de começar, ignorada")
            }
            Self::EmptyText { line } => write!(f, "linha {line}: legenda sem texto, ignorada"),
            Self::OutOfOrder => write!(f, "legendas fora de ordem foram reordenadas pelo tempo"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SrtError {
    Empty,
    NoValidCues,
}

impl fmt::Display for SrtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "o arquivo de legenda está vazio"),
            Self::NoValidCues => write!(f, "nenhuma legenda válida encontrada: o arquivo é mesmo um SRT?"),
        }
    }
}

impl std::error::Error for SrtError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSrt {
    pub cues: Vec<Cue>,
    pub warnings: Vec<SrtWarning>,
}

/// Faixa pronta para a UI: bytes do arquivo → texto decodificado → cues normalizados.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedSubtitles {
    pub encoding: String,
    pub had_encoding_errors: bool,
    pub cues: Vec<Cue>,
    pub warnings: Vec<SrtWarning>,
}

pub fn load(bytes: &[u8]) -> Result<LoadedSubtitles, SrtError> {
    let decoded = crate::encoding::decode(bytes);
    let parsed = parse(&decoded.text)?;
    Ok(LoadedSubtitles {
        encoding: decoded.encoding.to_owned(),
        had_encoding_errors: decoded.had_errors,
        cues: parsed.cues,
        warnings: parsed.warnings,
    })
}

pub fn parse(input: &str) -> Result<ParsedSrt, SrtError> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    if input.trim().is_empty() {
        return Err(SrtError::Empty);
    }
    let lines: Vec<&str> = input.lines().map(|l| l.trim_end_matches('\r')).collect();
    let timing_lines: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].contains("-->")).collect();

    let mut warnings = Vec::new();
    let mut cues = Vec::new();
    for (n, &at) in timing_lines.iter().enumerate() {
        let line = at + 1;
        let text_end = timing_lines
            .get(n + 1)
            .map_or(lines.len(), |&next| text_end_before(&lines, at + 1, next));
        let Some((start_ms, end_ms)) = parse_timing(lines[at]) else {
            warnings.push(SrtWarning::InvalidTimestamp { line });
            continue;
        };
        if end_ms <= start_ms {
            warnings.push(SrtWarning::EndNotAfterStart { line });
            continue;
        }
        let text = clean_text(&lines[at + 1..text_end]);
        if text.is_empty() {
            warnings.push(SrtWarning::EmptyText { line });
            continue;
        }
        let non_speech = is_non_speech(&text);
        cues.push(Cue {
            seq: 0,
            start_ms,
            end_ms,
            text,
            non_speech,
        });
    }

    if cues.is_empty() {
        return Err(SrtError::NoValidCues);
    }
    if cues.windows(2).any(|w| w[1].start_ms < w[0].start_ms) {
        cues.sort_by_key(|c| c.start_ms);
        warnings.push(SrtWarning::OutOfOrder);
    }
    for (i, cue) in cues.iter_mut().enumerate() {
        cue.seq = i as u32 + 1;
    }
    Ok(ParsedSrt { cues, warnings })
}

/// Fim (exclusivo) do texto de um cue cujo próximo tempo está em `next`: pula as linhas em branco
/// e o número de índice que antecedem a próxima linha de tempo.
fn text_end_before(lines: &[&str], from: usize, next: usize) -> usize {
    let mut end = next;
    while end > from && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    if end > from && is_index(lines[end - 1]) {
        end -= 1;
    }
    end
}

fn is_index(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty() && line.bytes().all(|b| b.is_ascii_digit())
}

fn parse_timing(line: &str) -> Option<(u64, u64)> {
    let (start, rest) = line.split_once("-->")?;
    // Depois do fim pode haver coordenadas de posição (`X1:… Y1:…`).
    let end = rest.split_whitespace().next()?;
    Some((parse_timestamp(start.trim())?, parse_timestamp(end)?))
}

/// `HH:MM:SS,mmm` (também aceita `.` nos milissegundos, hora com 1+ dígitos e `MM:SS,mmm`).
fn parse_timestamp(ts: &str) -> Option<u64> {
    let (clock, frac) = match ts.find([',', '.']) {
        Some(i) => (&ts[..i], &ts[i + 1..]),
        None => (ts, ""),
    };
    let parts: Vec<&str> = clock.split(':').collect();
    let (h, m, s) = match parts.as_slice() {
        [h, m, s] => (number(h)?, number(m)?, number(s)?),
        [m, s] => (0, number(m)?, number(s)?),
        _ => return None,
    };
    if m >= 60 || s >= 60 {
        return None;
    }
    let ms = match frac.len() {
        0 => 0,
        // Fração decimal: ",5" = 500 ms; mais de 3 dígitos são truncados.
        1..=3 => number(frac)? * 10u64.pow(3 - frac.len() as u32),
        _ => number(&frac[..3])?,
    };
    Some(((h * 60 + m) * 60 + s) * 1000 + ms)
}

fn number(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn clean_text(lines: &[&str]) -> String {
    lines
        .iter()
        .map(|l| strip_tags(l).trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Remove tags HTML (`<i>`, `</font>`, `<font color=…>`) e blocos de estilo ASS (`{\an8}`).
fn strip_tags(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(i) = rest.find(['<', '{']) {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let (is_tag, close) = if rest.as_bytes()[i] == b'<' {
            let name = after.strip_prefix('/').unwrap_or(after);
            (name.starts_with(|c: char| c.is_ascii_alphabetic()), '>')
        } else {
            (after.starts_with('\\'), '}')
        };
        match after.find(close) {
            Some(j) if is_tag => rest = &after[j + 1..],
            _ => {
                out.push(rest.as_bytes()[i] as char);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Só descrição sonora ou música: nada sobra fora de `[…]`, `(…)` e linhas cantadas (`♪`/`#`).
fn is_non_speech(text: &str) -> bool {
    text.lines().all(|line| {
        let line = line.trim();
        if line.starts_with(['♪', '♫', '#']) || line.ends_with(['♪', '♫']) {
            return true;
        }
        let mut depth = 0i32;
        let mut spoken = false;
        for c in line.chars() {
            match c {
                '[' | '(' => depth += 1,
                ']' | ')' => depth -= 1,
                c if depth <= 0 && c.is_alphanumeric() => spoken = true,
                _ => {}
            }
        }
        !spoken
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cues(input: &str) -> Vec<Cue> {
        parse(input).unwrap().cues
    }

    #[test]
    fn arquivo_basico() {
        let srt = "1\n00:00:01,000 --> 00:00:02,500\nHello there.\n\n2\n00:00:03,000 --> 00:00:04,000\nHi!\n";
        let c = cues(srt);
        assert_eq!(c.len(), 2);
        assert_eq!(
            (c[0].seq, c[0].start_ms, c[0].end_ms, c[0].text.as_str()),
            (1, 1000, 2500, "Hello there.")
        );
        assert_eq!((c[1].seq, c[1].text.as_str()), (2, "Hi!"));
    }

    #[test]
    fn bom_e_crlf() {
        let srt = "\u{feff}1\r\n00:00:01,000 --> 00:00:02,000\r\nLine one\r\nLine two\r\n\r\n";
        assert_eq!(cues(srt)[0].text, "Line one\nLine two");
    }

    #[test]
    fn ponto_nos_milissegundos_e_fracao_curta() {
        let c = cues("1\n00:00:01.5 --> 00:00:02.250\nX\n");
        assert_eq!((c[0].start_ms, c[0].end_ms), (1500, 2250));
    }

    #[test]
    fn coordenadas_apos_o_tempo_sao_ignoradas() {
        let c = cues("1\n00:00:01,000 --> 00:00:02,000 X1:100 X2:200 Y1:10 Y2:20\nX\n");
        assert_eq!(c[0].end_ms, 2000);
    }

    #[test]
    fn sem_indices_e_sem_linha_em_branco_entre_blocos() {
        let srt = "00:00:01,000 --> 00:00:02,000\nFirst\n00:00:03,000 --> 00:00:04,000\nSecond\n";
        let c = cues(srt);
        assert_eq!(
            c.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
            ["First", "Second"]
        );
    }

    #[test]
    fn numero_dentro_do_texto_nao_e_confundido_com_indice() {
        let srt = "1\n00:00:01,000 --> 00:00:02,000\nCount with me:\n42\n\n\
                   2\n00:00:03,000 --> 00:00:04,000\nOk\n";
        // O "42" vem antes de uma linha em branco e do índice "2": só o índice é descartado.
        assert_eq!(cues(srt)[0].text, "Count with me:\n42");
    }

    #[test]
    fn tempo_invalido_gera_aviso_e_segue() {
        let srt = "1\n00:00:xx,000 --> 00:00:02,000\nBroken\n\n2\n00:00:03,000 --> 00:00:04,000\nGood\n";
        let p = parse(srt).unwrap();
        assert_eq!(p.cues.len(), 1);
        assert_eq!(p.cues[0].text, "Good");
        assert_eq!(p.warnings, [SrtWarning::InvalidTimestamp { line: 2 }]);
    }

    #[test]
    fn minutos_ou_segundos_fora_da_faixa_sao_invalidos() {
        assert_eq!(parse_timestamp("00:61:00,000"), None);
        assert_eq!(parse_timestamp("00:00:60,000"), None);
    }

    #[test]
    fn fim_antes_do_inicio_e_texto_vazio_sao_descartados() {
        let srt = "1\n00:00:05,000 --> 00:00:04,000\nBackwards\n\n\
                   2\n00:00:06,000 --> 00:00:07,000\n<i></i>\n\n\
                   3\n00:00:08,000 --> 00:00:09,000\nOk\n";
        let p = parse(srt).unwrap();
        assert_eq!(p.cues.len(), 1);
        assert_eq!(
            p.warnings,
            [
                SrtWarning::EndNotAfterStart { line: 2 },
                SrtWarning::EmptyText { line: 6 }
            ]
        );
    }

    #[test]
    fn fora_de_ordem_e_reordenado_e_renumerado() {
        let srt = "1\n00:00:05,000 --> 00:00:06,000\nB\n\n2\n00:00:01,000 --> 00:00:02,000\nA\n";
        let p = parse(srt).unwrap();
        assert_eq!(
            p.cues
                .iter()
                .map(|c| (c.seq, c.text.as_str()))
                .collect::<Vec<_>>(),
            [(1, "A"), (2, "B")]
        );
        assert_eq!(p.warnings, [SrtWarning::OutOfOrder]);
    }

    #[test]
    fn sobreposicao_e_mantida() {
        let srt = "1\n00:00:01,000 --> 00:00:05,000\nA\n\n2\n00:00:03,000 --> 00:00:06,000\nB\n";
        let p = parse(srt).unwrap();
        assert_eq!(p.cues.len(), 2);
        assert!(p.warnings.is_empty());
    }

    #[test]
    fn remove_tags_html_e_ass_mas_preserva_texto_com_simbolos() {
        let srt = "1\n00:00:01,000 --> 00:00:02,000\n{\\an8}<i>Hello</i> <font color=\"#fff\">you</font>\n2 < 3 {ok}\n";
        assert_eq!(cues(srt)[0].text, "Hello you\n2 < 3 {ok}");
    }

    #[test]
    fn marca_efeitos_sonoros_e_musica_como_nao_fala() {
        let srt = "1\n00:00:01,000 --> 00:00:02,000\n[DOOR SLAMS]\n\n\
                   2\n00:00:03,000 --> 00:00:04,000\n(laughs)\n\n\
                   3\n00:00:05,000 --> 00:00:06,000\n♪ Never gonna stop ♪\n\n\
                   4\n00:00:07,000 --> 00:00:08,000\n[sighs] Fine.\n\n\
                   5\n00:00:09,000 --> 00:00:10,000\n- (whispers)\n- What?\n";
        let flags: Vec<bool> = cues(srt).iter().map(|c| c.non_speech).collect();
        assert_eq!(flags, [true, true, true, false, false]);
    }

    #[test]
    fn arquivo_vazio_ou_sem_legendas() {
        assert_eq!(parse(" \n\n"), Err(SrtError::Empty));
        assert_eq!(parse("\u{feff}"), Err(SrtError::Empty));
        assert_eq!(parse("isto não é uma legenda"), Err(SrtError::NoValidCues));
    }
}
