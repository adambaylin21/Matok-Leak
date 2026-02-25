// === Matok Frontend - Multi Stream Player ===

const streams = new Map(); // streamId -> { hls, statusInterval }
const videoGrid = document.getElementById('videoGrid');
const urlInput = document.getElementById('urlInput');
const emptyState = document.getElementById('emptyState');

// Enter để thêm stream
urlInput.addEventListener('keypress', (e) => {
    if (e.key === 'Enter') addStream();
});

// === Thêm stream mới ===
async function addStream() {
    const url = urlInput.value.trim();
    if (!url) return;
    if (!url.includes('.ts')) {
        showToast('Link phải chứa file .ts');
        return;
    }

    urlInput.disabled = true;
    document.getElementById('addBtn').disabled = true;

    try {
        const response = await fetch('/api/start', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ url })
        });

        const data = await response.json();

        if (!response.ok) {
            showToast(data.message || 'Lỗi không xác định');
            return;
        }

        const streamId = data.stream_id;

        // Tạo video card
        createVideoCard(streamId);

        // Xoá input
        urlInput.value = '';

        // Đợi đủ buffer rồi phát
        waitAndPlay(streamId);

    } catch (err) {
        showToast('Lỗi kết nối: ' + err.message);
    } finally {
        urlInput.disabled = false;
        document.getElementById('addBtn').disabled = false;
        urlInput.focus();
    }
}

// === Tạo video card ===
function createVideoCard(streamId) {
    emptyState.classList.add('hidden');

    const card = document.createElement('div');
    card.className = 'video-card';
    card.id = `card-${streamId}`;
    card.innerHTML = `
        <div class="video-wrapper">
            <video id="video-${streamId}" autoplay muted playsinline></video>
            <div id="overlay-${streamId}" class="video-overlay">
                <div class="spinner"></div>
                <span>Đang tải...</span>
            </div>
            <div class="video-controls">
                <button class="btn-mute" id="mute-${streamId}" onclick="toggleMute('${streamId}')" title="Bật tiếng">🔇</button>
                <button class="btn-fullscreen" onclick="goFullscreen('${streamId}')" title="Toàn màn hình">⛶</button>
                <button class="btn-close" onclick="removeStream('${streamId}')" title="Xóa stream">✕</button>
            </div>
            <div id="badge-${streamId}" class="status-badge starting">⏳</div>
        </div>
    `;

    videoGrid.appendChild(card);

    // Lưu vào map
    streams.set(streamId, { hls: null, statusInterval: null });

    // Bắt đầu polling
    startPolling(streamId);
}

// === Bật/tắt tiếng ===
function toggleMute(streamId) {
    const videoEl = document.getElementById(`video-${streamId}`);
    const muteBtn = document.getElementById(`mute-${streamId}`);
    if (!videoEl || !muteBtn) return;

    videoEl.muted = !videoEl.muted;
    muteBtn.textContent = videoEl.muted ? '🔇' : '🔊';
    muteBtn.title = videoEl.muted ? 'Bật tiếng' : 'Tắt tiếng';
}

// === Fullscreen ===
function goFullscreen(streamId) {
    const videoEl = document.getElementById(`video-${streamId}`);
    if (!videoEl) return;

    if (videoEl.requestFullscreen) {
        videoEl.requestFullscreen();
    } else if (videoEl.webkitRequestFullscreen) {
        videoEl.webkitRequestFullscreen();
    } else if (videoEl.webkitEnterFullscreen) {
        videoEl.webkitEnterFullscreen(); // iOS Safari
    }
}

// === Đợi buffer đủ rồi khởi tạo HLS ===
async function waitAndPlay(streamId) {
    const maxWait = 60;
    let waited = 0;

    while (waited < maxWait) {
        if (!streams.has(streamId)) return; // đã bị xoá

        try {
            const res = await fetch(`/api/status/${streamId}`);
            const status = await res.json();

            if (status.state === 'Playing') {
                initPlayer(streamId);
                return;
            }

            if (status.state && status.state.Error) {
                showCardError(streamId, status.state.Error);
                return;
            }
        } catch (e) {
            console.error(`[${streamId}] Poll error:`, e);
        }

        await sleep(1000);
        waited++;
    }

    showCardError(streamId, 'Timeout: không thể tải stream');
}

// === Khởi tạo HLS player ===
function initPlayer(streamId) {
    const streamData = streams.get(streamId);
    if (!streamData) return;

    const videoEl = document.getElementById(`video-${streamId}`);
    const overlay = document.getElementById(`overlay-${streamId}`);
    if (!videoEl) return;

    if (overlay) overlay.classList.add('hidden');

    if (Hls.isSupported()) {
        const hls = new Hls({
            liveSyncDurationCount: 3,
            liveMaxLatencyDurationCount: 6,
            liveDurationInfinity: true,
            enableWorker: true,
            lowLatencyMode: false,
            maxBufferLength: 30,
            maxMaxBufferLength: 60,
            maxBufferSize: 60 * 1000 * 1000,
            maxBufferHole: 0.5,
            manifestLoadingMaxRetry: 10,
            manifestLoadingRetryDelay: 1000,
            levelLoadingMaxRetry: 10,
            levelLoadingRetryDelay: 1000,
            fragLoadingMaxRetry: 10,
            fragLoadingRetryDelay: 1000,
        });

        hls.loadSource(`/api/${streamId}/stream.m3u8`);
        hls.attachMedia(videoEl);

        hls.on(Hls.Events.MANIFEST_PARSED, () => {
            videoEl.play().catch(() => {});
        });

        hls.on(Hls.Events.ERROR, (_, data) => {
            if (data.fatal) {
                switch (data.type) {
                    case Hls.ErrorTypes.NETWORK_ERROR:
                        hls.startLoad();
                        break;
                    case Hls.ErrorTypes.MEDIA_ERROR:
                        hls.recoverMediaError();
                        break;
                    default:
                        destroyPlayer(streamId);
                        showCardError(streamId, 'Lỗi phát video');
                        break;
                }
            }
        });

        streamData.hls = hls;
        streams.set(streamId, streamData);

    } else if (videoEl.canPlayType('application/vnd.apple.mpegurl')) {
        videoEl.src = `/api/${streamId}/stream.m3u8`;
        videoEl.addEventListener('loadedmetadata', () => {
            videoEl.play().catch(() => {});
        });
    }
}

// === Xoá stream ===
async function removeStream(streamId) {
    // Dừng + xóa backend
    try {
        await fetch(`/api/remove/${streamId}`, { method: 'DELETE' });
    } catch (e) {}

    destroyPlayer(streamId);
    stopPolling(streamId);

    // Xóa DOM
    const card = document.getElementById(`card-${streamId}`);
    if (card) {
        card.classList.add('removing');
        setTimeout(() => {
            card.remove();
            if (streams.size === 0) {
                emptyState.classList.remove('hidden');
            }
        }, 200);
    }

    streams.delete(streamId);
}

function destroyPlayer(streamId) {
    const streamData = streams.get(streamId);
    if (!streamData) return;

    if (streamData.hls) {
        streamData.hls.destroy();
        streamData.hls = null;
    }

    const videoEl = document.getElementById(`video-${streamId}`);
    if (videoEl) {
        videoEl.src = '';
        videoEl.load();
    }
}

// === Status polling ===
function startPolling(streamId) {
    const streamData = streams.get(streamId);
    if (!streamData) return;

    streamData.statusInterval = setInterval(() => pollStatus(streamId), 1500);
    streams.set(streamId, streamData);
}

function stopPolling(streamId) {
    const streamData = streams.get(streamId);
    if (!streamData) return;

    if (streamData.statusInterval) {
        clearInterval(streamData.statusInterval);
        streamData.statusInterval = null;
    }
}

async function pollStatus(streamId) {
    if (!streams.has(streamId)) return;

    try {
        const res = await fetch(`/api/status/${streamId}`);
        const status = await res.json();

        const badge = document.getElementById(`badge-${streamId}`);
        if (!badge) return;

        if (typeof status.state === 'string') {
            switch (status.state) {
                case 'Starting':
                    badge.className = 'status-badge starting';
                    badge.textContent = '⏳';
                    break;
                case 'Playing':
                    badge.className = 'status-badge playing';
                    badge.textContent = '▶ ' + status.buffered_segments;
                    break;
                case 'Stopped':
                    badge.className = 'status-badge stopped';
                    badge.textContent = '⏹';
                    break;
            }
        } else if (status.state && status.state.Error) {
            badge.className = 'status-badge error';
            badge.textContent = '❌';
            badge.title = status.state.Error;
        }
    } catch (e) {}
}

// === Helpers ===
function showCardError(streamId, msg) {
    const overlay = document.getElementById(`overlay-${streamId}`);
    if (overlay) {
        overlay.innerHTML = `<span class="error-text">❌ ${msg}</span>`;
        overlay.classList.remove('hidden');
    }
}

function showToast(msg) {
    const toast = document.createElement('div');
    toast.className = 'toast';
    toast.textContent = msg;
    document.body.appendChild(toast);
    setTimeout(() => toast.classList.add('show'), 10);
    setTimeout(() => {
        toast.classList.remove('show');
        setTimeout(() => toast.remove(), 300);
    }, 3000);
}

function sleep(ms) {
    return new Promise(resolve => setTimeout(resolve, ms));
}

// === Cleanup ===
window.addEventListener('beforeunload', () => {
    for (const [streamId] of streams) {
        destroyPlayer(streamId);
        stopPolling(streamId);
    }
});
