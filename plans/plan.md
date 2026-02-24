# Matok - HLS Segment Stitcher & Web Player

## Tổng quan
Chương trình Rust với giao diện web, nhận đầu vào là link `.ts` segment từ nền tảng livestream, tự động tải các segment liên tục và phát video mượt mà trên trình duyệt.

## Kiến trúc hệ thống

```mermaid
graph TD
    subgraph Frontend
        A[Input: Nhap link .ts] --> B[Submit to API]
        F[hls.js Player] --> G[Video Element]
    end
    
    subgraph Backend - Rust / Actix-web
        B --> C[Link Parser Module]
        C --> D[Segment Fetcher - async task]
        D --> E[Segment Store - in-memory buffer]
        E --> H[HLS Playlist Generator]
        H --> I[GET /api/stream.m3u8]
        E --> J[GET /api/segment/:id]
    end
    
    I --> F
    J --> F
```

## Cấu trúc link phân tích

```
https://bcdn5.livcdn.com/live/501_1794319014225113090_abc17d4f9e5169f2cf095758a60ffc00_QX-{SEGMENT_NUM}.ts?txspiseq=108293655882040930945
```

| Thành phần | Giá trị | Ghi chú |
|---|---|---|
| Base URL | `https://bcdn5.livcdn.com/live/` | CDN endpoint |
| Stream prefix | `501_..._QX` | Định danh stream |
| Segment number | `1771909522` | Tăng dần |
| Extension | `.ts` | MPEG Transport Stream |
| Query string | `txspiseq=...` | Có thể là token auth |

## Tech Stack

| Component | Technology |
|---|---|
| Backend language | Rust |
| HTTP framework | Actix-web 4 |
| HTTP client | reqwest - async |
| Async runtime | Tokio |
| Frontend player | hls.js |
| UI | HTML + CSS + vanilla JS |

## Cấu trúc project

```
Matok/
├── Cargo.toml
├── src/
│   ├── main.rs              # Entry point, HTTP server setup
│   ├── link_parser.rs       # Parse link .ts, extract template
│   ├── segment_fetcher.rs   # Async segment downloader
│   ├── stream_manager.rs    # Quản lý buffer, state của stream
│   └── hls_generator.rs     # Tạo m3u8 playlist động
├── static/
│   ├── index.html           # Giao diện web
│   ├── style.css            # Styling
│   └── app.js               # Frontend logic + hls.js integration
├── plans/
│   └── plan.md
└── link.txt
```

## API Endpoints

| Method | Path | Mô tả |
|---|---|---|
| GET | `/` | Serve giao diện web |
| POST | `/api/start` | Bắt đầu stream, nhận link .ts, trả về stream_id |
| POST | `/api/stop` | Dừng stream |
| GET | `/api/stream.m3u8` | HLS playlist động - live |
| GET | `/api/segment/{num}` | Proxy segment .ts đã tải về |
| GET | `/api/status` | Trạng thái stream hiện tại |

## Chi tiết module

### 1. Link Parser
- Input: URL gốc dạng `...QX-1771909522.ts?txspiseq=...`
- Output: Template URL với placeholder cho segment number
- Logic: Dùng regex tìm pattern số trước `.ts`

### 2. Segment Fetcher
- Chạy async task riêng biệt
- Bắt đầu từ segment number trong link gốc
- Tải liên tiếp: N, N+1, N+2, ...
- Retry logic: nếu segment chưa sẵn sàng, chờ 1-2 giây rồi thử lại
- Giữ buffer trước 5-10 segments
- Dọn dẹp segment cũ để tiết kiệm RAM

### 3. HLS Playlist Generator
- Tạo m3u8 playlist dạng live
- Cập nhật liên tục khi có segment mới
- Format:
```m3u8
#EXTM3U
#EXT-X-VERSION:3
#EXT-X-TARGETDURATION:3
#EXT-X-MEDIA-SEQUENCE:{start_seq}
#EXTINF:2.0,
/api/segment/{seq1}
#EXTINF:2.0,
/api/segment/{seq2}
...
```

### 4. Stream Manager
- Quản lý state: idle, fetching, playing, error
- Giữ map segment_num -> bytes trong memory
- Sliding window: giữ tối đa ~50 segments, xóa cũ nhất
- Thread-safe với Arc + RwLock

### 5. Frontend
- Ô nhập link .ts
- Nút Start/Stop
- Video player sử dụng hls.js
- Hiển thị trạng thái: đang tải segment nào, buffer status
- Auto-reconnect nếu mất kết nối

## Flow hoạt động

```mermaid
sequenceDiagram
    participant U as User
    participant FE as Frontend
    participant BE as Backend
    participant CDN as Livestream CDN

    U->>FE: Nhập link .ts
    FE->>BE: POST /api/start với link
    BE->>BE: Parse link, extract template
    BE->>CDN: Tải segment N
    BE->>CDN: Tải segment N+1
    BE->>CDN: Tải segment N+2...
    
    FE->>BE: GET /api/stream.m3u8
    BE-->>FE: m3u8 playlist
    
    loop hls.js polling
        FE->>BE: GET /api/stream.m3u8
        BE-->>FE: Updated playlist
        FE->>BE: GET /api/segment/N
        BE-->>FE: .ts data
        FE->>FE: Play video
    end
    
    Note over BE,CDN: Backend liên tục tải segment mới
```

## Xử lý phát mượt mà

1. **Pre-buffer**: Tải trước 5 segments trước khi báo ready cho frontend
2. **Adaptive polling**: Segment fetcher điều chỉnh tốc độ tải dựa trên response time
3. **Retry with backoff**: Nếu segment chưa ready, thử lại sau 500ms, 1s, 2s
4. **Sliding window playlist**: m3u8 chỉ chứa ~10 segment gần nhất
5. **Error recovery**: Frontend tự reconnect khi gặp lỗi

## Xử lý txspiseq

- **Chiến lược 1**: Giữ nguyên txspiseq từ link gốc cho mọi segment
- **Chiến lược 2**: Nếu chiến lược 1 thất bại - 403/401, thử bỏ query param
- **Chiến lược 3**: Nếu cả 2 thất bại, báo lỗi cho user

## Dependencies - Cargo.toml

```toml
[dependencies]
actix-web = "4"
actix-files = "0.6"
reqwest = { version = "0.12", features = ["rustls-tls"] }
tokio = { version = "1", features = ["full"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
regex = "1"
log = "0.4"
env_logger = "0.11"
```
