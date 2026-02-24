mod link_parser;
mod segment_fetcher;
mod stream_manager;

use actix_files as fs;
use actix_web::{web, App, HttpResponse, HttpServer};
use log::info;
use serde::Deserialize;

use crate::stream_manager::{SharedStreamManager, StreamState};

/// Request body cho start stream
#[derive(Deserialize)]
struct StartRequest {
    url: String,
}

/// API: Bắt đầu stream
async fn api_start(
    manager: web::Data<SharedStreamManager>,
    body: web::Json<StartRequest>,
) -> HttpResponse {
    let url = body.url.trim().to_string();
    info!("Nhận yêu cầu bắt đầu stream: {}", url);

    // Parse link
    match link_parser::parse_ts_link(&url) {
        Ok(parsed) => {
            info!(
                "Parse link thành công: segment bắt đầu = {}",
                parsed.start_segment
            );

            // Dừng stream cũ nếu có
            {
                let mut mgr = manager.write().await;
                mgr.stop();
            }

            // Đợi chút cho fetcher cũ dừng
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;

            // Bắt đầu stream mới
            let session_id;
            {
                let mut mgr = manager.write().await;
                session_id = mgr.start(parsed);
            }

            // Spawn fetcher task với session_id
            let mgr_clone = manager.get_ref().clone();
            tokio::spawn(async move {
                segment_fetcher::run_fetcher(mgr_clone, session_id).await;
            });

            HttpResponse::Ok().json(serde_json::json!({
                "status": "ok",
                "message": "Stream đã bắt đầu"
            }))
        }
        Err(e) => {
            HttpResponse::BadRequest().json(serde_json::json!({
                "status": "error",
                "message": e
            }))
        }
    }
}

/// API: Dừng stream
async fn api_stop(manager: web::Data<SharedStreamManager>) -> HttpResponse {
    let mut mgr = manager.write().await;
    mgr.stop();
    info!("Stream đã dừng");
    HttpResponse::Ok().json(serde_json::json!({
        "status": "ok",
        "message": "Stream đã dừng"
    }))
}

/// API: Lấy trạng thái stream
async fn api_status(manager: web::Data<SharedStreamManager>) -> HttpResponse {
    let mgr = manager.read().await;
    let status = mgr.get_status();
    HttpResponse::Ok().json(status)
}

/// API: Lấy HLS playlist m3u8
async fn api_playlist(manager: web::Data<SharedStreamManager>) -> HttpResponse {
    let mgr = manager.read().await;

    match mgr.state {
        StreamState::Playing | StreamState::Starting => {
            let playlist = mgr.generate_playlist();
            HttpResponse::Ok()
                .content_type("application/vnd.apple.mpegurl")
                .insert_header(("Cache-Control", "no-cache, no-store"))
                .insert_header(("Access-Control-Allow-Origin", "*"))
                .body(playlist)
        }
        StreamState::Idle => HttpResponse::ServiceUnavailable().json(serde_json::json!({
            "error": "Chưa có stream nào đang chạy"
        })),
        StreamState::Stopped => HttpResponse::ServiceUnavailable().json(serde_json::json!({
            "error": "Stream đã dừng"
        })),
        StreamState::Error(ref e) => HttpResponse::ServiceUnavailable().json(serde_json::json!({
            "error": format!("Stream lỗi: {}", e)
        })),
    }
}

/// API: Lấy segment data
async fn api_segment(
    manager: web::Data<SharedStreamManager>,
    path: web::Path<u64>,
) -> HttpResponse {
    let segment_num = path.into_inner();
    let mgr = manager.read().await;

    match mgr.get_segment(segment_num) {
        Some(segment) => HttpResponse::Ok()
            .content_type("video/mp2t")
            .insert_header(("Cache-Control", "public, max-age=3600"))
            .insert_header(("Access-Control-Allow-Origin", "*"))
            .body(segment.data.clone()),
        None => HttpResponse::NotFound().json(serde_json::json!({
            "error": format!("Segment {} không tìm thấy", segment_num)
        })),
    }
}

/// CORS preflight handler
async fn cors_preflight() -> HttpResponse {
    HttpResponse::Ok()
        .insert_header(("Access-Control-Allow-Origin", "*"))
        .insert_header(("Access-Control-Allow-Methods", "GET, POST, OPTIONS"))
        .insert_header(("Access-Control-Allow-Headers", "Content-Type"))
        .finish()
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    // Khởi tạo logger
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    // Tạo shared state
    let manager = stream_manager::create_shared_manager();

    let bind_addr = "127.0.0.1:8080";
    info!("🚀 Matok server đang chạy tại http://{}", bind_addr);
    info!("📺 Mở trình duyệt và truy cập http://{}", bind_addr);

    HttpServer::new(move || {
        App::new()
            .app_data(web::Data::new(manager.clone()))
            // API routes
            .route("/api/start", web::post().to(api_start))
            .route("/api/stop", web::post().to(api_stop))
            .route("/api/status", web::get().to(api_status))
            .route("/api/stream.m3u8", web::get().to(api_playlist))
            .route("/api/segment/{num}", web::get().to(api_segment))
            // CORS preflight
            .route("/api/{tail:.*}", web::method(actix_web::http::Method::OPTIONS).to(cors_preflight))
            // Serve static files
            .service(fs::Files::new("/", "./static").index_file("index.html"))
    })
    .bind(bind_addr)?
    .run()
    .await
}
