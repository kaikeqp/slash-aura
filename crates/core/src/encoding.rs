//! Decodificação de arquivos de legenda com codificação desconhecida.
//!
//! Ordem: BOM (inclusive UTF-16, que o chardetng não detecta) → UTF-8 válido → palpite do
//! chardetng com dica `.br` (legendas pt-BR antigas costumam vir em windows-1252).

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::Encoding;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    pub text: String,
    /// Nome WHATWG da codificação usada (ex.: `UTF-8`, `windows-1252`).
    pub encoding: &'static str,
    /// Houve bytes inválidos substituídos por `�`.
    pub had_errors: bool,
}

pub fn decode(bytes: &[u8]) -> Decoded {
    if let Some((encoding, bom_len)) = Encoding::for_bom(bytes) {
        return decode_with(encoding, &bytes[bom_len..]);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Decoded {
            text: text.to_owned(),
            encoding: encoding_rs::UTF_8.name(),
            had_errors: false,
        };
    }
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(bytes, true);
    let encoding = detector.guess(Some(b"br"), Utf8Detection::Deny);
    decode_with(encoding, bytes)
}

fn decode_with(encoding: &'static Encoding, bytes: &[u8]) -> Decoded {
    let (text, had_errors) = encoding.decode_without_bom_handling(bytes);
    Decoded {
        text: text.into_owned(),
        encoding: encoding.name(),
        had_errors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRASE: &str = "Você não está sozinho. Ação!";

    #[test]
    fn utf8_sem_bom() {
        let d = decode(FRASE.as_bytes());
        assert_eq!(
            (d.text.as_str(), d.encoding, d.had_errors),
            (FRASE, "UTF-8", false)
        );
    }

    #[test]
    fn utf8_com_bom_remove_o_bom() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(FRASE.as_bytes());
        let d = decode(&bytes);
        assert_eq!((d.text.as_str(), d.encoding), (FRASE, "UTF-8"));
    }

    #[test]
    fn utf16le_com_bom() {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(FRASE.encode_utf16().flat_map(u16::to_le_bytes));
        let d = decode(&bytes);
        assert_eq!((d.text.as_str(), d.encoding), (FRASE, "UTF-16LE"));
    }

    #[test]
    fn windows_1252_legado() {
        let texto = "1\n00:00:01,000 --> 00:00:02,000\nVocê não está sozinho, coração.\n\n\
                     2\n00:00:03,000 --> 00:00:04,000\nAção e emoção são lições.\n";
        let (bytes, _, _) = encoding_rs::WINDOWS_1252.encode(texto);
        let d = decode(&bytes);
        assert_eq!(
            (d.text.as_str(), d.encoding, d.had_errors),
            (texto, "windows-1252", false)
        );
    }
}
