# Kế hoạch nâng cấp Matok: Hỗ trợ Multi-Stream

## 1. Tổng quan

### Hiện tại
- Hệ thống chỉ quản lý **1 stream duy nhất** qua `SharedStreamManager` (single `Arc<RwLock<StreamManager>>`)
- Khi bắt đầu stream mới, stream cũ bị dừng (`mgr.stop()`)
- API không có khái niệm stream_id
- Frontend chỉ có 1 video player

### Mục tiêu
- Hỗ trợ **nhiều stream đồng thời**, không giới hạn số lượng
- Mỗi stream có **player riêng**, **trạng thái riêng**, **nút điều khiển riêng**
- Có nút **"Thêm stream"** để tạo thêm ô nhập link + player mới
- Các stream hoạt động **hoàn toàn độc lập**

---

## 2. Kiến trúc mới

### Sơ đồ kiến trúc

```mermaid
graph TD
    A[Frontend - Multi Player UI] -->|POST /api/start| B[API Layer]
    A -->|POST /api/stop/stream_id| B
    A -->|GET /api/status/stream_id| B
    A -->|GET /api/stream_id/stream.m3u8| B
    A -->|GET /api/stream_id/segment/num| B
    
    B --> C[MultiStreamManager]
    C --> D1[StreamManager 1]
    C --> D2[StreamManager 2]
    C --> D3[StreamManager N...]
    
    D1 --> F1[Fetcher Task 1]
    D2 --> F2[Fetcher Task 2]
    D3 --> F3[Fetcher Task N...]
```

### Luồng hoạt động

```mermaid
sequenceDiagram
    participant User
    participant Frontend
    participant API
    participant MultiMgr as MultiStreamManager
    participant Fetcher

    User->>Frontend: Click Thêm stream
    Frontend->>Frontend: Tạo UI panel mới
    User->>Frontend: Nhập link + Click Phát
    Frontend->>API: POST /api/start với url
    API->>MultiMgr: Tạo StreamManager mới, trả về stream_id
    MultiMgr->>Fetcher: Spawn fetcher task cho stream_id
    API->>Frontend: Response với stream_id
    Frontend->>API: Poll GET /api/status/stream_id
    Frontend->>API: GET /api/stream_id/stream.m3u8
    Frontend->>Frontend: Khởi tạo HLS player cho stream_id
```

---

## 3. Chi tiết thay đổi Backend

### 3.1. Tạo `MultiStreamManager` trong `stream_manager.rs`

Thay đổi từ single manager sang HashMap:

```rust
// Cấu trúc mới
pub struct MultiStreamManager {
    pub streams: HashMap<String, StreamManager>,
    next_id: u64,
}

impl MultiStreamManager {
    pub fn new() -> Self { ... }
    
    // Tạo stream mới, trả về stream_id
    pub fn create_stream(&mut self, parsed_link: ParsedLink) -> String { ... }
    
    // Lấy stream theo id
    pub fn get_stream(&self, id: &str) -> Option<&StreamManager> { ... }
    pub fn get_stream_mut(&mut self, id: &str) -> Option<&mut StreamManager> { ... }
    
    // Dừng stream cụ thể
    pub fn stop_stream(&mut self, id: &str) { ... }
    
    // Xóa stream đã dừng
    pub fn remove_stream(&mut self, id: &str) { ... }
    
    // Dừng tất cả
    pub fn stop_all(&mut self) { ... }
    
    // Lấy danh sách tất cả stream
    pub fn list_streams(&self) -> Vec<StreamListItem> { ... }
}

pub type SharedMultiStreamManager = Arc<RwLock<MultiStreamManager>>;
```

`StreamManager` hiện tại giữ nguyên logic, chỉ được quản lý bởi `MultiStreamManager`.

### 3.2. Cập nhật API endpoints trong `main.rs`

| API cũ | API mới | Mô tả |
|--------|---------|-------|
| `POST /api/start` | `POST /api/start` | Body: `{url}`. Response trả về `stream_id` |
| `POST /api/stop` | `POST /api/stop/{stream_id}` | Dừng stream cụ thể |
| `GET /api/status` | `GET /api/status/{stream_id}` | Trạng thái stream cụ thể |
| `GET /api/stream.m3u8` | `GET /api/{stream_id}/stream.m3u8` | Playlist của stream cụ thể |
| `GET /api/segment/{num}` | `GET /api/{stream_id}/segment/{num}` | Segment của stream cụ thể |
| *(không có)* | `GET /api/streams` | Danh sách tất cả stream đang chạy |
| *(không có)* | `POST /api/stop-all` | Dừng tất cả stream |

### 3.3. Cập nhật `segment_fetcher.rs`

- `run_fetcher` nhận thêm `stream_id: String` thay vì chỉ `session_id`
- Truy cập stream qua `multi_manager.streams[stream_id]` thay vì trực tiếp
- Logic fetch giữ nguyên, chỉ thay đổi cách truy cập manager

---

## 4. Chi tiết thay đổi Frontend

### 4.1. HTML (`index.html`)

- Giữ header, thêm nút **"+ Thêm stream"** ở phía trên
- Tạo container `#streamsContainer` để chứa nhiều stream panel
- Mỗi stream panel có: input, nút phát/dừng/xóa, video player, status bar

### 4.2. JavaScript (`app.js`)

- Chuyển từ biến global sang **Map/Object** quản lý nhiều stream
- Mỗi stream entry: `{ streamId, hlsPlayer, statusInterval, elements }`
- Hàm `addStreamPanel()` tạo DOM elements cho stream mới
- Hàm `removeStreamPanel(panelId)` xóa panel + dừng stream
- Cập nhật tất cả API calls để include `stream_id`

### 4.3. CSS (`style.css`)

- Style cho `.stream-panel` (mỗi stream 1 card)
- Layout dọc (stack) các stream panel
- Nút xóa stream (X) ở góc panel
- Responsive: stream panel full-width trên mobile

---

## 5. Các file cần thay đổi

| File | Loại thay đổi |
|------|---------------|
| `src/stream_manager.rs` | Thêm `MultiStreamManager`, giữ `StreamManager` |
| `src/main.rs` | Refactor toàn bộ API routes + shared state |
| `src/segment_fetcher.rs` | Cập nhật `run_fetcher` nhận `stream_id` |
| `src/link_parser.rs` | **Không đổi** |
| `static/index.html` | Redesign layout cho multi-stream |
| `static/app.js` | Viết lại logic quản lý multi-stream |
| `static/style.css` | Thêm style cho stream panels |
| `Cargo.toml` | Thêm dependency `uuid` để tạo stream_id |
