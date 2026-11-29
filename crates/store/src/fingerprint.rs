//! Impressão parcial de um arquivo de vídeo: tamanho + primeiro e último MiB.
//! Reconhece o mesmo arquivo depois de movido ou renomeado sem ler gigabytes.
//! FNV-1a de 64 bits: estável entre versões do Rust (ao contrário do `DefaultHasher`).

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

const SAMPLE: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    pub size_bytes: u64,
    pub hash: String,
}

pub fn fingerprint(path: &Path) -> io::Result<Fingerprint> {
    let mut file = File::open(path)?;
    let size_bytes = file.metadata()?.len();
    let mut hash = Fnv::new();
    hash.write(&size_bytes.to_le_bytes());
    let mut buffer = vec![0; SAMPLE.min(size_bytes) as usize];
    file.read_exact(&mut buffer)?;
    hash.write(&buffer);
    if size_bytes > SAMPLE {
        let tail = SAMPLE.min(size_bytes - SAMPLE);
        file.seek(SeekFrom::End(-(tail as i64)))?;
        buffer.resize(tail as usize, 0);
        file.read_exact(&mut buffer)?;
        hash.write(&buffer);
    }
    Ok(Fingerprint {
        size_bytes,
        hash: format!("{:016x}", hash.0),
    })
}

struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesmo_conteudo_mesma_impressao_mesmo_em_outro_caminho() {
        let dir = tempfile::tempdir().unwrap();
        let content: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        let (a, b) = (dir.path().join("a.mp4"), dir.path().join("renomeado.mp4"));
        std::fs::write(&a, &content).unwrap();
        std::fs::write(&b, &content).unwrap();
        assert_eq!(fingerprint(&a).unwrap(), fingerprint(&b).unwrap());
        assert_eq!(fingerprint(&a).unwrap().size_bytes, 3_000_000);
    }

    #[test]
    fn conteudo_diferente_no_fim_muda_a_impressao() {
        let dir = tempfile::tempdir().unwrap();
        let mut content = vec![7u8; 3_000_000];
        let a = dir.path().join("a.mp4");
        std::fs::write(&a, &content).unwrap();
        *content.last_mut().unwrap() = 8;
        let b = dir.path().join("b.mp4");
        std::fs::write(&b, &content).unwrap();
        assert_ne!(fingerprint(&a).unwrap().hash, fingerprint(&b).unwrap().hash);
    }

    #[test]
    fn arquivo_pequeno() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.mp4");
        std::fs::write(&a, b"abc").unwrap();
        assert_eq!(fingerprint(&a).unwrap().size_bytes, 3);
    }
}
