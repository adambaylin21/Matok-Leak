use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::link_parser::ParsedLink;

/// Trạng thái của stream
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub enum StreamState {
    Idle,
    Starting,
    Playing,
    Error(String),
    Stopped,
}

/// Thông tin segment đã tải
#[derive(Debug, Clone)]
pub struct SegmentData {
    pub data: Vec<u8>,
    pub duration: f64, // estimated duration in seconds
}

/// Cấu hình stream
#[derive(Debug, Clone)]
pub struct StreamConfig {
    /// Số segment tối đa giữ trong buffer
    pub max_segments: usize,
    /// Số segment tải trước trước khi bắt đầu phát
    pub prebuffer_count: usize,
    /// Thời lượng ước tính mỗi segment (giây)
    pub segment_duration: f64,
    /// Số segment hiển thị trong playlist m3u8
    pub playlist_size: usize,
}

impl Default for StreamConfig {
    fn default() -> Self {
        Self {
            max_segments: 100,
            prebuffer_count: 3,
            segment_duration: 2.0,
            playlist_size: 10,
        }
    }
}

/// Quản lý một stream đơn lẻ
#[derive(Debug)]
pub struct StreamManager {
    /// Trạng thái hiện tại
    pub state: StreamState,
    /// Parsed link template
    pub parsed_link: Option<ParsedLink>,
    /// Buffer chứa segment data, key là segment number
    pub segments: BTreeMap<u64, SegmentData>,
    /// Segment number đang tải
    pub current_fetching: u64,
    /// Segment number nhỏ nhất trong buffer
    pub earliest_segment: u64,
    /// Segment number mới nhất đã tải xong
    pub latest_segment: u64,
    /// Cấu hình
    pub config: StreamConfig,
    /// Session ID - tăng mỗi lần start mới, dùng để cancel fetcher cũ
    pub session_id: u64,
    /// Có cần dùng query string không (auto-detect)
    pub use_query: bool,
}

impl StreamManager {
    pub fn new() -> Self {
        Self {
            state: StreamState::Idle,
            parsed_link: None,
            segments: BTreeMap::new(),
            current_fetching: 0,
            earliest_segment: 0,
            latest_segment: 0,
            config: StreamConfig::default(),
            session_id: 0,
            use_query: true,
        }
    }

    /// Bắt đầu stream mới - trả về session_id
    pub fn start(&mut self, parsed_link: ParsedLink) -> u64 {
        let start = parsed_link.start_segment;
        self.parsed_link = Some(parsed_link);
        self.segments.clear();
        self.current_fetching = start;
        self.earliest_segment = start;
        self.latest_segment = 0;
        self.state = StreamState::Starting;
        self.session_id += 1;
        self.use_query = true;
        self.session_id
    }

    /// Kiểm tra session có còn active không
    pub fn is_session_active(&self, session_id: u64) -> bool {
        self.session_id == session_id && self.state != StreamState::Stopped
    }

    /// Thêm segment đã tải vào buffer
    pub fn add_segment(&mut self, segment_num: u64, data: Vec<u8>) {
        let segment = SegmentData {
            data,
            duration: self.config.segment_duration,
        };
        self.segments.insert(segment_num, segment);

        if segment_num > self.latest_segment {
            self.latest_segment = segment_num;
        }

        // Kiểm tra nếu đủ prebuffer, chuyển sang Playing
        if self.state == StreamState::Starting {
            let buffered = self.segments.len();
            if buffered >= self.config.prebuffer_count {
                self.state = StreamState::Playing;
            }
        }

        // Dọn dẹp segment cũ nếu vượt quá giới hạn
        self.cleanup_old_segments();
    }

    /// Lấy segment data
    pub fn get_segment(&self, segment_num: u64) -> Option<&SegmentData> {
        self.segments.get(&segment_num)
    }

    /// Dọn dẹp segment cũ
    fn cleanup_old_segments(&mut self) {
        while self.segments.len() > self.config.max_segments {
            if let Some((&oldest_key, _)) = self.segments.iter().next() {
                self.segments.remove(&oldest_key);
                self.earliest_segment = self
                    .segments
                    .keys()
                    .next()
                    .copied()
                    .unwrap_or(self.earliest_segment);
            } else {
                break;
            }
        }
    }

    /// Dừng stream
    pub fn stop(&mut self) {
        self.state = StreamState::Stopped;
        // session_id giữ nguyên, fetcher sẽ tự dừng khi thấy state != active
    }

    /// Tạo HLS m3u8 playlist
    pub fn generate_playlist(&self, stream_id: &str) -> String {
        let mut playlist = String::new();
        playlist.push_str("#EXTM3U\n");
        playlist.push_str("#EXT-X-VERSION:3\n");
        playlist.push_str(&format!(
            "#EXT-X-TARGETDURATION:{}\n",
            self.config.segment_duration.ceil() as u64
        ));

        // Lấy N segment gần nhất
        let segment_keys: Vec<u64> = self.segments.keys().copied().collect();
        let start_idx = if segment_keys.len() > self.config.playlist_size {
            segment_keys.len() - self.config.playlist_size
        } else {
            0
        };
        let visible_segments = &segment_keys[start_idx..];

        if let Some(&first) = visible_segments.first() {
            playlist.push_str(&format!("#EXT-X-MEDIA-SEQUENCE:{}\n", first));
        } else {
            playlist.push_str("#EXT-X-MEDIA-SEQUENCE:0\n");
        }

        for &seg_num in visible_segments {
            if let Some(seg) = self.segments.get(&seg_num) {
                playlist.push_str(&format!("#EXTINF:{:.1},\n", seg.duration));
                playlist.push_str(&format!("/api/{}/segment/{}\n", stream_id, seg_num));
            }
        }

        playlist
    }

    /// Lấy trạng thái hiện tại
    pub fn get_status(&self) -> StreamStatus {
        StreamStatus {
            state: self.state.clone(),
            buffered_segments: self.segments.len(),
            current_fetching: self.current_fetching,
            latest_segment: self.latest_segment,
            earliest_segment: self.earliest_segment,
        }
    }
}

/// Quản lý nhiều stream đồng thời
#[derive(Debug)]
pub struct MultiStreamManager {
    /// HashMap chứa tất cả stream, key là stream_id
    pub streams: HashMap<String, StreamManager>,
}

impl MultiStreamManager {
    pub fn new() -> Self {
        Self {
            streams: HashMap::new(),
        }
    }

    /// Tạo stream mới, trả về (stream_id, session_id)
    pub fn create_stream(&mut self, parsed_link: ParsedLink) -> (String, u64) {
        let stream_id = Uuid::new_v4().to_string()[..8].to_string();
        let mut manager = StreamManager::new();
        let session_id = manager.start(parsed_link);
        self.streams.insert(stream_id.clone(), manager);
        (stream_id, session_id)
    }

    /// Lấy stream theo id (immutable)
    pub fn get_stream(&self, id: &str) -> Option<&StreamManager> {
        self.streams.get(id)
    }

    /// Lấy stream theo id (mutable)
    pub fn get_stream_mut(&mut self, id: &str) -> Option<&mut StreamManager> {
        self.streams.get_mut(id)
    }

    /// Dừng stream cụ thể
    pub fn stop_stream(&mut self, id: &str) -> bool {
        if let Some(mgr) = self.streams.get_mut(id) {
            mgr.stop();
            true
        } else {
            false
        }
    }

    /// Xóa stream (chỉ xóa nếu đã dừng)
    pub fn remove_stream(&mut self, id: &str) -> bool {
        if let Some(mgr) = self.streams.get(id) {
            if mgr.state == StreamState::Stopped {
                self.streams.remove(id);
                return true;
            }
        }
        // Nếu chưa dừng, dừng rồi xóa
        if let Some(mgr) = self.streams.get_mut(id) {
            mgr.stop();
        }
        self.streams.remove(id).is_some()
    }

    /// Dừng tất cả stream
    pub fn stop_all(&mut self) {
        for mgr in self.streams.values_mut() {
            mgr.stop();
        }
    }

    /// Lấy danh sách tất cả stream
    pub fn list_streams(&self) -> Vec<StreamListItem> {
        self.streams
            .iter()
            .map(|(id, mgr)| StreamListItem {
                stream_id: id.clone(),
                state: mgr.state.clone(),
                buffered_segments: mgr.segments.len(),
                current_fetching: mgr.current_fetching,
                latest_segment: mgr.latest_segment,
            })
            .collect()
    }
}

/// Shared state type cho multi-stream
pub type SharedMultiStreamManager = Arc<RwLock<MultiStreamManager>>;

pub fn create_shared_manager() -> SharedMultiStreamManager {
    Arc::new(RwLock::new(MultiStreamManager::new()))
}

/// Trạng thái để serialize cho API - một stream
#[derive(Debug, Clone, serde::Serialize)]
pub struct StreamStatus {
    pub state: StreamState,
    pub buffered_segments: usize,
    pub current_fetching: u64,
    pub latest_segment: u64,
    pub earliest_segment: u64,
}

/// Thông tin tóm tắt stream trong danh sách
#[derive(Debug, Clone, serde::Serialize)]
pub struct StreamListItem {
    pub stream_id: String,
    pub state: StreamState,
    pub buffered_segments: usize,
    pub current_fetching: u64,
    pub latest_segment: u64,
}
