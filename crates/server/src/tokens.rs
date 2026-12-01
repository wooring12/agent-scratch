//! 임베딩 모델(Qwen3-Embedding)의 토크나이저로 토큰 수를 센다.
//!
//! 조각 길이 상한을 '실제 임베딩 모델이 보는 토큰 수'로 맞추기 위해 쓴다.
use tokenizers::Tokenizer;

use crate::AnyError;

pub struct Tokens(Tokenizer);

impl Tokens {
    pub fn load(path: &str) -> Result<Self, AnyError> {
        Ok(Self(Tokenizer::from_file(path)?))
    }

    pub fn count(&self, text: &str) -> usize {
        match self.0.encode(text, false) {
            Ok(encoding) => encoding.get_ids().len(),
            Err(_) => text.chars().count(), // 토크나이저가 실패하면 글자 수로 대신한다(더 보수적)
        }
    }

    /// 토큰마다 원문 안 (시작, 끝) 바이트 위치.
    pub fn offsets(&self, text: &str) -> Vec<(usize, usize)> {
        self.0.encode(text, false).map(|e| e.get_offsets().to_vec()).unwrap_or_default()
    }
}
