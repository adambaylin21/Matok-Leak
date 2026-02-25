mod link_parser;
mod segment_fetcher;
mod stream_manager;

use actix_files as fs;
use actix_web::{web, App, HttpResponse, HttpServer};
use log::info;
use serde::Deserialize;

use crate::stream_manager::{SharedMultiStreamManager, StreamState};

/// Request body cho start stream
#[derive(Deserialize)]
struct StartRequest {
    url: String,
}

/// API: Bắt đầu stream mới - trả về stream_id
async fn api_start(
    manager: web::Data<SharedMultiStreamManager>,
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

            // Tạo stream mới trong MultiStreamManager
            let (stream_id, session_id) = {
                let mut mgr = manager.write().await;
                mgr.create_stream(parsed)
            };

            info!(
                "Stream mới tạo: stream_id={}, session_id={}",
                stream_id, session_id
            );

            // Spawn fetcher task cho stream mới
            let mgr_clone = manager.get_ref().clone();
            let sid = stream_id.clone();
            tokio::spawn(async move {
                segment_fetcher::run_fetcher(mgr_clone, sid, session_id).await;
            });

            HttpResponse::Ok().json(serde_json::json!({
                "status": "ok",
                "message": "Stream đã bắt đầu",
                "stream_id": stream_id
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

/// API: Dừng stream cụ thể
async fn api_stop(
    manager: web::Data<SharedMultiStreamManager>,
    path: web::Path<String>,
) -> HttpResponse {
    let stream_id = path.into_inner();
    let mut mgr = manager.write().await;

    if mgr.stop_stream(&stream_id) {
        info!("Stream {} đã dừng", stream_id);
        HttpResponse::Ok().json(serde_json::json!({
            "status": "ok",
            "message": format!("Stream {} đã dừng", stream_id)
        }))
    } else {
        HttpResponse::NotFound().json(serde_json::json!({
            "status": "error",
            "message": format!("Stream {} không tìm thấy", stream_id)
        }))
    }
}

/// API: Xóa stream
async fn api_remove(
    manager: web::Data<SharedMultiStreamManager>,
    path: web::Path<String>,
) -> HttpResponse {
    let stream_id = path.into_inner();
    let mut mgr = manager.write().await;

    if mgr.remove_stream(&stream_id) {
        info!("Stream {} đã xóa", stream_id);
        HttpResponse::Ok().json(serde_json::json!({
            "status": "ok",
            "message": format!("Stream {} đã xóa", stream_id)
        }))
    } else {
        HttpResponse::NotFound().json(serde_json::json!({
            "status": "error",
            "message": format!("Stream {} không tìm thấy", stream_id)
        }))
    }
}

/// API: Dừng tất cả stream
async fn api_stop_all(manager: web::Data<SharedMultiStreamManager>) -> HttpResponse {
    let mut mgr = manager.write().await;
    mgr.stop_all();
    info!("Tất cả stream đã dừng");
    HttpResponse::Ok().json(serde_json::json!({
        "status": "ok",
        "message": "Tất cả stream đã dừng"
    }))
}

/// API: Lấy trạng thái stream cụ thể
async fn api_status(
    manager: web::Data<SharedMultiStreamManager>,
    path: web::Path<String>,
) -> HttpResponse {
    let stream_id = path.into_inner();
    let mgr = manager.read().await;

    match mgr.get_stream(&stream_id) {
        Some(stream) => {
            let status = stream.get_status();
            HttpResponse::Ok().json(status)
        }
        None => HttpResponse::NotFound().json(serde_json::json!({
            "error": format!("Stream {} không tìm thấy", stream_id)
        })),
    }
}

/// API: Lấy danh sách tất cả stream
async fn api_list_streams(manager: web::Data<SharedMultiStreamManager>) -> HttpResponse {
    let mgr = manager.read().await;
    let streams = mgr.list_streams();
    HttpResponse::Ok().json(serde_json::json!({
        "streams": streams
    }))
}

/// API: Lấy HLS playlist m3u8 cho stream cụ thể
async fn api_playlist(
    manager: web::Data<SharedMultiStreamManager>,
    path: web::Path<String>,
) -> HttpResponse {
    let stream_id = path.into_inner();
    let mgr = manager.read().await;

    match mgr.get_stream(&stream_id) {
        Some(stream) => match stream.state {
            StreamState::Playing | StreamState::Starting => {
                let playlist = stream.generate_playlist(&stream_id);
                HttpResponse::Ok()
                    .content_type("application/vnd.apple.mpegurl")
                    .insert_header(("Cache-Control", "no-cache, no-store"))
                    .insert_header(("Access-Control-Allow-Origin", "*"))
                    .body(playlist)
            }
            StreamState::Idle => HttpResponse::ServiceUnavailable().json(serde_json::json!({
                "error": "Stream chưa bắt đầu"
            })),
            StreamState::Stopped => HttpResponse::ServiceUnavailable().json(serde_json::json!({
                "error": "Stream đã dừng"
            })),
            StreamState::Error(ref e) => {
                HttpResponse::ServiceUnavailable().json(serde_json::json!({
                    "error": format!("Stream lỗi: {}", e)
                }))
            }
        },
        None => HttpResponse::NotFound().json(serde_json::json!({
            "error": format!("Stream {} không tìm thấy", stream_id)
        })),
    }
}

/// API: Lấy segment data cho stream cụ thể
async fn api_segment(
    manager: web::Data<SharedMultiStreamManager>,
    path: web::Path<(String, u64)>,
) -> HttpResponse {
    let (stream_id, segment_num) = path.into_inner();
    let mgr = manager.read().await;

    match mgr.get_stream(&stream_id) {
        Some(stream) => match stream.get_segment(segment_num) {
            Some(segment) => HttpResponse::Ok()
                .content_type("video/mp2t")
                .insert_header(("Cache-Control", "public, max-age=3600"))
                .insert_header(("Access-Control-Allow-Origin", "*"))
                .body(segment.data.clone()),
            None => HttpResponse::NotFound().json(serde_json::json!({
                "error": format!("Segment {} không tìm thấy", segment_num)
            })),
        },
        None => HttpResponse::NotFound().json(serde_json::json!({
            "error": format!("Stream {} không tìm thấy", stream_id)
        })),
    }
}

/// CORS preflight handler
async fn cors_preflight() -> HttpResponse {
    HttpResponse::Ok()
        .insert_header(("Access-Control-Allow-Origin", "*"))
        .insert_header(("Access-Control-Allow-Methods", "GET, POST, DELETE, OPTIONS"))
        .insert_header(("Access-Control-Allow-Headers", "Content-Type"))
        .finish()
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    // Khởi tạo logger
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    // Tạo shared state
    let manager = stream_manager::create_shared_manager();

    let bind_addr = "127.0.0.1:8282";
    info!("🚀 Matok server đang chạy tại http://{}", bind_addr);
    info!("📺 Mở trình duyệt và truy cập http://{}", bind_addr);

    HttpServer::new(move || {
        App::new()
            .app_data(web::Data::new(manager.clone()))
            // API routes - Multi stream
            .route("/api/start", web::post().to(api_start))
            .route("/api/stop-all", web::post().to(api_stop_all))
            .route("/api/streams", web::get().to(api_list_streams))
            .route("/api/stop/{stream_id}", web::post().to(api_stop))
            .route("/api/remove/{stream_id}", web::delete().to(api_remove))
            .route("/api/status/{stream_id}", web::get().to(api_status))
            .route(
                "/api/{stream_id}/stream.m3u8",
                web::get().to(api_playlist),
            )
            .route(
                "/api/{stream_id}/segment/{num}",
                web::get().to(api_segment),
            )
            // CORS preflight
            .route(
                "/api/{tail:.*}",
                web::method(actix_web::http::Method::OPTIONS).to(cors_preflight),
            )
            // Serve static files
            .service(fs::Files::new("/", "./static").index_file("index.html"))
    })
    .bind(bind_addr)?
    .run()
    .await
}
