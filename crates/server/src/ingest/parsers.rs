//! 문서 종류별 파서. 결과는 모두 같은 모양(Parsed)이다.
//!
//! raw_text : 추출한 본문 전체
//! blocks   : 문단 단위 구간. 각 구간은 raw_text 안 위치(바이트 start, end)와 제목 경로, 쪽 번호를 가진다.
//! 조각 나누기(chunker)는 종류와 무관하게 blocks만 본다.
use std::net::IpAddr;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Map, Value};

/// 사용자에게 그대로 보여줄 수 있는 실패 사유.
#[derive(Debug)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ParseError {}

fn fail<T>(message: impl Into<String>) -> Result<T, ParseError> {
    Err(ParseError(message.into()))
}

pub struct Block {
    pub start: usize,
    pub end: usize,
    pub heading_path: Vec<String>,
    pub page: Option<i32>,
}

pub struct Parsed {
    pub title: String,
    pub raw_text: String,
    pub blocks: Vec<Block>,
    pub meta: Map<String, Value>,
}

static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(#{1,6})[ \t]+(.+?)[ \t]*#*[ \t]*$").unwrap());
static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(```|~~~)").unwrap());
static TRAILING_SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]+\n").unwrap());
// 마크다운 그림 `![설명](주소)` 과 링크 `[글자](주소 "제목")`. 주소 안의 괄호 한 겹까지 허용한다.
static MD_IMAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!\[[^\]]*\]\((?:[^()]|\([^()]*\))*\)").unwrap());
// 각주 표시 `[\[22\]](#cite_note-…)` — 본문 안 위치로 가는 링크라 통째로 지운다.
static MD_FOOTNOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\\\[[^\]]*\\\]\]\(#[^)]*\)").unwrap());
static MD_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]*)\]\((?:[^()]|\([^()]*\))*\)").unwrap());

fn clean(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n").replace('\0', "")
}

/// 제목(#) 줄로 제목 경로를 만들고, 빈 줄로 문단을 나눈다. 코드 블록은 한 덩어리로 둔다.
/// headings=false 면 일반 텍스트로 보고 빈 줄 기준 문단만 나눈다.
pub fn parse_markdown(text: &str, fallback_title: &str, headings: bool) -> Result<Parsed, ParseError> {
    let text = clean(text);
    let mut blocks: Vec<Block> = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new(); // (제목 단계, 제목 글)
    let mut title: Option<String> = None;
    let mut para: Option<(usize, usize)> = None; // 진행 중인 문단의 (시작, 끝)
    let mut in_fence = false;
    let mut pos = 0;

    // 진행 중이던 문단을 구간 목록에 넣는다.
    fn flush(para: &mut Option<(usize, usize)>, stack: &[(usize, String)], blocks: &mut Vec<Block>) {
        if let Some((start, end)) = para.take() {
            blocks.push(Block { start, end, heading_path: stack.iter().map(|(_, t)| t.clone()).collect(), page: None });
        }
    }

    for line in text.split('\n') {
        let (line_start, line_end) = (pos, pos + line.len());
        pos = line_end + 1;
        if headings && FENCE.is_match(line) {
            para = Some((para.map_or(line_start, |(s, _)| s), line_end));
            in_fence = !in_fence;
            if !in_fence {
                flush(&mut para, &stack, &mut blocks);
            }
            continue;
        }
        if in_fence {
            para = Some((para.map_or(line_start, |(s, _)| s), line_end));
            continue;
        }
        if headings {
            if let Some(found) = HEADING.captures(line) {
                flush(&mut para, &stack, &mut blocks);
                let level = found[1].len();
                let heading = found[2].trim().to_string();
                while stack.last().is_some_and(|(l, _)| *l >= level) {
                    stack.pop();
                }
                if title.is_none() && level == 1 {
                    title = Some(heading.clone());
                }
                stack.push((level, heading));
                continue;
            }
        }
        if line.trim().is_empty() {
            flush(&mut para, &stack, &mut blocks);
            continue;
        }
        para = Some((para.map_or(line_start, |(s, _)| s), line_end));
    }
    flush(&mut para, &stack, &mut blocks);

    if blocks.is_empty() {
        return fail("본문 없음");
    }
    Ok(Parsed { title: title.unwrap_or_else(|| fallback_title.to_string()), raw_text: text, blocks, meta: Map::new() })
}

/// 빈 줄로 나뉜 문단들의 (시작, 끝) 바이트 위치. 앞뒤 공백은 뺀다.
fn paragraph_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut current: Option<(usize, usize)> = None;
    let mut pos = 0;
    for line in text.split('\n') {
        let (line_start, line_end) = (pos, pos + line.len());
        pos = line_end + 1;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            spans.extend(current.take());
            continue;
        }
        let lead = line.len() - line.trim_start().len();
        let start = line_start + lead;
        let end = start + trimmed.len();
        current = Some((current.map_or(start, |(s, _)| s), end));
    }
    spans.extend(current);
    spans
}

/// 쪽마다 글자를 뽑아 빈 줄 기준 문단으로 나눈다. 쪽 번호를 구간에 남긴다.
pub fn parse_pdf(data: &[u8], fallback_title: &str) -> Result<Parsed, ParseError> {
    // PDF 라이브러리는 깨진 파일에서 멈춰 버릴(panic) 수 있어 따로 받아 낸다.
    let pages = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem_by_pages(data))
        .map_err(|_| ParseError("PDF 읽기 실패(파일 구조 오류)".into()))?
        .map_err(|e| ParseError(format!("PDF 읽기 실패: {e}")))?;

    let mut raw_text = String::new();
    let mut blocks = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        let text = clean(page);
        let text = TRAILING_SPACE.replace_all(&text, "\n");
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        if !raw_text.is_empty() {
            raw_text.push_str("\n\n"); // 쪽 사이에 넣는 빈 줄
        }
        let base = raw_text.len();
        for (start, end) in paragraph_spans(text) {
            blocks.push(Block { start: base + start, end: base + end, heading_path: Vec::new(), page: Some(index as i32 + 1) });
        }
        raw_text.push_str(text);
    }
    if blocks.is_empty() {
        return fail("추출된 글자 없음(스캔 PDF 가능성)");
    }
    let mut meta = Map::new();
    meta.insert("pages".into(), json!(pages.len()));
    Ok(Parsed { title: fallback_title.to_string(), raw_text, blocks, meta })
}

/// 웹 페이지에서 본문만 추려 마크다운으로 바꾼 뒤 마크다운 파서에 넘긴다.
pub fn parse_html(html: &str, url: &str) -> Result<Parsed, ParseError> {
    let mut readability = dom_smoothie::Readability::new(html, Some(url), None)
        .map_err(|e| ParseError(format!("웹 페이지 본문 추출 실패: {e}")))?;
    let article = readability.parse().map_err(|e| ParseError(format!("웹 페이지 본문 추출 실패: {e}")))?;
    let markdown = htmd::convert(&article.content).map_err(|e| ParseError(format!("웹 페이지 변환 실패: {e}")))?;
    if markdown.trim().is_empty() {
        return fail("웹 페이지 본문 추출 실패");
    }
    // 검색용 본문에는 링크 주소와 그림이 필요 없다. 그림은 지우고 링크는 글자만 남긴다.
    let markdown = MD_IMAGE.replace_all(&markdown, "");
    let markdown = MD_FOOTNOTE.replace_all(&markdown, "");
    let markdown = MD_LINK.replace_all(&markdown, "$1");
    let title = article.title.trim().to_string();
    let mut parsed = parse_markdown(&markdown, if title.is_empty() { url } else { &title }, true)?;
    if !title.is_empty() {
        parsed.title = title;
    }
    Ok(parsed)
}

// ── 웹 수집 ────────────────────────────────────────────────────────────────────
fn is_internal(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() || v4.is_multicast()
                || v4.is_broadcast()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64) // 100.64.0.1/10 (Tailscale 등 공유 주소)
        }
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.is_unspecified() || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00 // 사설(fc00::/7)
                || (v6.segments()[0] & 0xffc0) == 0xfe80 // 링크 로컬
                || v6.to_ipv4_mapped().is_some_and(|v4| is_internal(IpAddr::V4(v4)))
        }
    }
}

/// 내부망·자기 자신 주소로 가는 요청을 막는다(수집 기능이 내부 서비스를 긁지 못하게).
async fn check_public_host(host: &str, port: u16, allow_private: bool) -> Result<(), ParseError> {
    if allow_private {
        return Ok(());
    }
    let addrs = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| ParseError(format!("주소 확인 실패: {host}")))?;
    for addr in addrs {
        if is_internal(addr.ip()) {
            return fail(format!("내부망 주소는 수집 불가: {host}"));
        }
    }
    Ok(())
}

pub struct Fetched {
    pub url: String,
    pub content_type: String,
    pub charset: Option<String>,
    pub body: Vec<u8>,
}

/// 받은 바이트를 글자로 바꾼다. 응답이 알려 준 인코딩(예: euc-kr)이 있으면 그것으로, 없으면 UTF-8로 읽는다.
pub fn decode_text(body: &[u8], charset: Option<&str>) -> String {
    let encoding = charset
        .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    encoding.decode(body).0.into_owned()
}

/// 웹 주소의 내용을 받아 온다. 이동(redirect)은 5번까지 직접 따라가며 매번 주소를 검사한다.
pub async fn fetch_url(url: &str, max_bytes: usize, allow_private: bool) -> Result<Fetched, ParseError> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .user_agent("agent-scratch/0.1")
        .build()
        .map_err(|e| ParseError(format!("웹 요청 준비 실패: {e}")))?;
    let mut url = url.to_string();
    for _ in 0..6 {
        let parsed = url::Url::parse(&url).map_err(|_| ParseError("주소 형식 오류".into()))?;
        let host = parsed.host_str().unwrap_or_default().to_string();
        if !matches!(parsed.scheme(), "http" | "https") || host.is_empty() {
            return fail("http/https 주소만 가능");
        }
        check_public_host(&host, parsed.port_or_known_default().unwrap_or(80), allow_private).await?;
        let mut resp = client.get(parsed.clone()).send().await.map_err(|e| ParseError(format!("웹 요청 실패: {e}")))?;
        let status = resp.status();
        if status.is_redirection() {
            if let Some(location) = resp.headers().get("location").and_then(|v| v.to_str().ok()) {
                url = parsed.join(location).map_err(|_| ParseError("이동 주소 형식 오류".into()))?.to_string();
                continue;
            }
        }
        if !status.is_success() {
            return fail(format!("웹 응답 {}", status.as_u16()));
        }
        let header = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
        let content_type = header.split(';').next().unwrap_or("").trim().to_string();
        let charset = header.split("charset=").nth(1).map(|c| c.trim().trim_matches('"').to_string());
        let mut body = Vec::new();
        while let Some(piece) = resp.chunk().await.map_err(|e| ParseError(format!("웹 응답 읽기 실패: {e}")))? {
            body.extend_from_slice(&piece);
            if body.len() > max_bytes {
                return fail("웹 문서 크기 초과");
            }
        }
        return Ok(Fetched { url, content_type, charset, body });
    }
    fail("이동(redirect) 횟수 초과")
}
