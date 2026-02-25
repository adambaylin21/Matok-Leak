use log::{error, info, warn};
use std::time::Duration;

use crate::stream_manager::{SharedMultiStreamManager, StreamState};

/// Chạy vòng lặp tải segment liên tục cho một stream cụ thể
/// Được spawn như một tokio task riêng biệt
/// stream_id dùng để xác định stream nào trong MultiStreamManager
/// session_id dùng để cancel fetcher khi start stream mới
pub async fn run_fetcher(manager: SharedMultiStreamManager, stream_id: String, session_id: u64) {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .danger_accept_invalid_certs(true)
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")
        .build()
        .unwrap();

    // Lấy parsed link
    let parsed_link = {
        let mgr = manager.read().await;
        match mgr.get_stream(&stream_id) {
            Some(stream) => match &stream.parsed_link {
                Some(link) => link.clone(),
                None => {
                    error!("Stream [{}] không có parsed link", stream_id);
                    return;
                }
            },
            None => {
                error!("Stream [{}] không tồn tại", stream_id);
                return;
            }
        }
    };

    let mut current_segment = parsed_link.start_segment;
    let mut consecutive_errors = 0u32;
    let max_consecutive_errors = 30;
    let mut use_query = true;

    info!(
        "Fetcher [stream={}, session={}] bắt đầu từ segment {} - URL prefix: {}",
        stream_id, session_id, current_segment, parsed_link.prefix
    );

    loop {
        // Kiểm tra session có còn active không
        {
            let mgr = manager.read().await;
            match mgr.get_stream(&stream_id) {
                Some(stream) => {
                    if !stream.is_session_active(session_id) {
                        info!(
                            "Fetcher [stream={}, session={}] dừng - session không còn active",
                            stream_id, session_id
                        );
                        return;
                    }
                }
                None => {
                    info!(
                        "Fetcher [stream={}, session={}] dừng - stream đã bị xóa",
                        stream_id, session_id
                    );
                    return;
                }
            }
        }

        // Tạo URL cho segment hiện tại
        let url = if use_query {
            parsed_link.build_url(current_segment)
        } else {
            parsed_link.build_url_no_query(current_segment)
        };

        // Tải segment
        match fetch_segment(&client, &url).await {
            Ok(data) => {
                let data_len = data.len();
                info!(
                    "Fetcher [stream={}, session={}] segment {} OK - {} bytes",
                    stream_id, session_id, current_segment, data_len
                );

                // Kiểm tra lại session trước khi lưu
                {
                    let mut mgr = manager.write().await;
                    match mgr.get_stream_mut(&stream_id) {
                        Some(stream) => {
                            if !stream.is_session_active(session_id) {
                                info!(
                                    "Fetcher [stream={}, session={}] dừng sau khi tải",
                                    stream_id, session_id
                                );
                                return;
                            }
                            stream.add_segment(current_segment, data);
                            stream.current_fetching = current_segment + 1;
                            stream.use_query = use_query;
                        }
                        None => {
                            info!(
                                "Fetcher [stream={}, session={}] dừng - stream đã bị xóa",
                                stream_id, session_id
                            );
                            return;
                        }
                    }
                }

                current_segment += 1;
                consecutive_errors = 0;

                // Delay nhỏ giữa các segment để không quá tải
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(e) => {
                // Kiểm tra session còn active không
                {
                    let mgr = manager.read().await;
                    match mgr.get_stream(&stream_id) {
                        Some(stream) => {
                            if !stream.is_session_active(session_id) {
                                info!(
                                    "Fetcher [stream={}, session={}] dừng khi gặp lỗi",
                                    stream_id, session_id
                                );
                                return;
                            }
                        }
                        None => {
                            info!(
                                "Fetcher [stream={}, session={}] dừng - stream đã bị xóa",
                                stream_id, session_id
                            );
                            return;
                        }
                    }
                }

                // Nếu lỗi 403/401 và đang dùng query, thử bỏ query
                if use_query && (e.contains("403") || e.contains("401")) {
                    warn!(
                        "Fetcher [stream={}, session={}] segment {} lỗi auth, thử bỏ query: {}",
                        stream_id, session_id, current_segment, e
                    );
                    use_query = false;
                    continue;
                }

                // Nếu lỗi 404, có thể segment chưa sẵn sàng
                if e.contains("404") || e.contains("Not Found") {
                    consecutive_errors += 1;
                    if consecutive_errors >= max_consecutive_errors {
                        error!(
                            "Fetcher [stream={}, session={}] quá {} lỗi liên tiếp, stream có thể đã kết thúc",
                            stream_id, session_id, max_consecutive_errors
                        );
                        let mut mgr = manager.write().await;
                        if let Some(stream) = mgr.get_stream_mut(&stream_id) {
                            if stream.is_session_active(session_id) {
                                stream.state = StreamState::Error(
                                    "Stream có thể đã kết thúc hoặc link hết hạn".to_string(),
                                );
                            }
                        }
                        return;
                    }

                    // Chờ rồi thử lại - backoff tăng dần
                    let wait = Duration::from_millis(500 * (consecutive_errors as u64).min(4));
                    warn!(
                        "Fetcher [stream={}, session={}] segment {} chưa sẵn sàng, chờ {:?} (lần {})",
                        stream_id, session_id, current_segment, wait, consecutive_errors
                    );
                    tokio::time::sleep(wait).await;
                    continue;
                }

                // Các lỗi khác
                consecutive_errors += 1;
                if consecutive_errors >= max_consecutive_errors {
                    error!(
                        "Fetcher [stream={}, session={}] quá nhiều lỗi, dừng",
                        stream_id, session_id
                    );
                    let mut mgr = manager.write().await;
                    if let Some(stream) = mgr.get_stream_mut(&stream_id) {
                        if stream.is_session_active(session_id) {
                            stream.state =
                                StreamState::Error(format!("Lỗi tải segment: {}", e));
                        }
                    }
                    return;
                }

                warn!(
                    "Fetcher [stream={}, session={}] lỗi segment {}: {}. Thử lại (lần {})",
                    stream_id, session_id, current_segment, e, consecutive_errors
                );
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

/// Tải một segment từ URL
async fn fetch_segment(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Request error: {}", e))?;

    let status = response.status();
    if !status.is_success() {
        return Err(format!("HTTP {}: {}", status.as_u16(), status.as_str()));
    }

    let bytes = response
        .bytes()
        .await
        .map_err(|e| format!("Read body error: {}", e))?;

    if bytes.is_empty() {
        return Err("Empty response body".to_string());
    }

    Ok(bytes.to_vec())
}
