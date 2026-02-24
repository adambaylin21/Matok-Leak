use regex::Regex;

/// Kết quả parse từ link .ts
#[derive(Debug, Clone)]
pub struct ParsedLink {
    /// Phần URL trước segment number (e.g. "https://bcdn5.livcdn.com/live/501_..._QX-")
    pub prefix: String,
    /// Segment number ban đầu
    pub start_segment: u64,
    /// Phần URL sau segment number (e.g. ".ts")
    pub suffix: String,
    /// Query string đầy đủ (e.g. "?txspiseq=...")
    pub query: String,
}

impl ParsedLink {
    /// Tạo URL cho một segment number cụ thể
    pub fn build_url(&self, segment_num: u64) -> String {
        format!("{}{}{}{}", self.prefix, segment_num, self.suffix, self.query)
    }

    /// Tạo URL không có query string (fallback)
    pub fn build_url_no_query(&self, segment_num: u64) -> String {
        format!("{}{}{}", self.prefix, segment_num, self.suffix)
    }
}

/// Parse link .ts để tách ra các thành phần
/// 
/// Input: "https://bcdn5.livcdn.com/live/501_1794319014225113090_abc17d4f9e5169f2cf095758a60ffc00_QX-1771909522.ts?txspiseq=108293655882040930945"
/// 
/// Output: ParsedLink { prefix: "...QX-", start_segment: 1771909522, suffix: ".ts", query: "?txspiseq=..." }
pub fn parse_ts_link(url: &str) -> Result<ParsedLink, String> {
    // Tách query string
    let (path_part, query) = if let Some(idx) = url.find('?') {
        (&url[..idx], &url[idx..])
    } else {
        (url, "")
    };

    // Tìm số cuối cùng trước .ts
    let re = Regex::new(r"^(.*?)(\d+)(\.ts)$")
        .map_err(|e| format!("Regex error: {}", e))?;

    if let Some(caps) = re.captures(path_part) {
        let prefix = caps.get(1).unwrap().as_str().to_string();
        let segment_str = caps.get(2).unwrap().as_str();
        let suffix = caps.get(3).unwrap().as_str().to_string();

        let start_segment = segment_str
            .parse::<u64>()
            .map_err(|e| format!("Không thể parse segment number '{}': {}", segment_str, e))?;

        Ok(ParsedLink {
            prefix,
            start_segment,
            suffix,
            query: query.to_string(),
        })
    } else {
        Err(format!(
            "Link không đúng định dạng. Cần có dạng: ...NUMBER.ts\nLink nhận được: {}",
            url
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_ts_link() {
        let url = "https://bcdn5.livcdn.com/live/501_1794319014225113090_abc17d4f9e5169f2cf095758a60ffc00_QX-1771909522.ts?txspiseq=108293655882040930945";
        let result = parse_ts_link(url).unwrap();

        assert_eq!(result.start_segment, 1771909522);
        assert_eq!(result.suffix, ".ts");
        assert!(result.prefix.ends_with("QX-"));
        assert_eq!(result.query, "?txspiseq=108293655882040930945");
    }

    #[test]
    fn test_build_url() {
        let url = "https://example.com/stream-100.ts?token=abc";
        let parsed = parse_ts_link(url).unwrap();

        assert_eq!(
            parsed.build_url(101),
            "https://example.com/stream-101.ts?token=abc"
        );
        assert_eq!(
            parsed.build_url_no_query(101),
            "https://example.com/stream-101.ts"
        );
    }

    #[test]
    fn test_invalid_link() {
        assert!(parse_ts_link("https://example.com/video.mp4").is_err());
    }
}
