//! 구조 기준 + 길이 상한 조각 나누기.
//!
//! 규칙
//! 1. 조각은 제목 구역(heading_path)이 바뀌는 곳을 넘지 않는다.
//! 2. 한 구역 안에서는 문단을 차례로 담다가 max_tokens를 넘기 직전에 끊는다.
//! 3. 문단 하나가 상한보다 길면 문장 단위로, 문장도 길면 토큰 창 단위로 자른다.
//! 4. 같은 구역 안에서 끊긴 경우, 앞 조각의 끝부분(overlap_tokens 이내)을 다음 조각 앞에 겹쳐 넣는다.
//!
//! 위치는 모두 raw_text 안의 바이트 위치다(DB에 넣을 때 글자 위치로 바꾼다).
use super::parsers::Block;
use crate::tokens::Tokens;

/// 더 쪼개지 않는 최소 단위(문단, 문장, 토큰 창).
#[derive(Clone)]
struct Unit {
    start: usize,
    end: usize,
    tokens: usize,
    heading_path: Vec<String>,
    page: Option<i32>,
}

pub struct Chunk {
    pub seq: i32,
    pub heading_path: Vec<String>,
    pub page_from: Option<i32>,
    pub page_to: Option<i32>,
    pub start: usize,
    pub end: usize,
    pub token_count: i32,
    pub content: String,
}

/// 문장들의 (시작, 끝) 바이트 위치. 문장은 마침 부호 뒤 공백, 줄바꿈, 글 끝에서 끝난다.
fn sentence_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        let after = index + ch.len_utf8();
        let ends = ch == '\n'
            || (matches!(ch, '.' | '!' | '?' | '。' | '？' | '！') && chars.peek().is_some_and(|(_, next)| next.is_whitespace()));
        if ends {
            spans.push((start, after));
            start = after;
        }
    }
    if start < text.len() {
        spans.push((start, text.len()));
    }
    spans
}

/// 글자 중간을 가리키는 위치를 앞쪽 글자 경계로 당긴다.
fn floor_boundary(text: &str, mut index: usize) -> usize {
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn split_block(tokens: &Tokens, raw: &str, block: &Block, max_tokens: usize) -> Vec<Unit> {
    let unit = |start: usize, end: usize, count: usize| Unit {
        start,
        end,
        tokens: count,
        heading_path: block.heading_path.clone(),
        page: block.page,
    };
    let text = &raw[block.start..block.end];
    let total = tokens.count(text);
    if total <= max_tokens {
        return vec![unit(block.start, block.end, total)];
    }

    let mut units = Vec::new();
    for (span_start, span_end) in sentence_spans(text) {
        let segment = &text[span_start..span_end];
        let trimmed = segment.trim();
        if trimmed.is_empty() {
            continue;
        }
        let sentence_start = block.start + span_start + (segment.len() - segment.trim_start().len());
        let count = tokens.count(trimmed);
        if count <= max_tokens {
            units.push(unit(sentence_start, sentence_start + trimmed.len(), count));
            continue;
        }
        // 문장 하나가 상한보다 길 때: 토큰 창으로 자른다.
        let spans = tokens.offsets(trimmed);
        for window in spans.chunks(max_tokens) {
            let start = floor_boundary(trimmed, window[0].0);
            let end = floor_boundary(trimmed, window[window.len() - 1].1);
            if end > start {
                units.push(unit(sentence_start + start, sentence_start + end, window.len()));
            }
        }
    }
    units
}

pub fn build_chunks(tokens: &Tokens, raw: &str, blocks: &[Block], max_tokens: usize, overlap_tokens: usize) -> Vec<Chunk> {
    let units: Vec<Unit> = blocks.iter().flat_map(|b| split_block(tokens, raw, b, max_tokens)).collect();

    let mut chunks: Vec<Chunk> = Vec::new();
    let mut current: Vec<Unit> = Vec::new();
    let mut current_tokens = 0;

    // 담아 둔 단위들을 조각 하나로 만든다.
    let emit = |current: &[Unit], chunks: &mut Vec<Chunk>| {
        let (Some(first), Some(last)) = (current.first(), current.last()) else { return };
        let content = &raw[first.start..last.end];
        let pages: Vec<i32> = current.iter().filter_map(|u| u.page).collect();
        chunks.push(Chunk {
            seq: chunks.len() as i32,
            heading_path: first.heading_path.clone(),
            page_from: pages.iter().min().copied(),
            page_to: pages.iter().max().copied(),
            start: first.start,
            end: last.end,
            token_count: tokens.count(content) as i32,
            content: content.to_string(),
        });
    };

    for unit in units {
        let new_section = current.first().is_some_and(|first| first.heading_path != unit.heading_path);
        if !current.is_empty() && (new_section || current_tokens + unit.tokens > max_tokens) {
            emit(&current, &mut chunks);
            let previous = std::mem::take(&mut current);
            current_tokens = 0;
            if !new_section && overlap_tokens > 0 {
                // 앞 조각의 끝에서부터 overlap_tokens 이내로 거슬러 올라가며 겹칠 단위를 고른다.
                let mut tail_tokens = 0;
                let mut tail_from = previous.len();
                for (index, prev) in previous.iter().enumerate().rev() {
                    if tail_tokens + prev.tokens > overlap_tokens {
                        break;
                    }
                    tail_tokens += prev.tokens;
                    tail_from = index;
                }
                // 겹침 때문에 새 조각이 상한을 넘거나, 앞 조각 전체를 다시 담게 되면 겹치지 않는다.
                if tail_from > 0 && tail_from < previous.len() && tail_tokens + unit.tokens <= max_tokens {
                    current = previous[tail_from..].to_vec();
                    current_tokens = tail_tokens;
                }
            }
        }
        current_tokens += unit.tokens;
        current.push(unit);
    }
    emit(&current, &mut chunks);
    chunks
}
