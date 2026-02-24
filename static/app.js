// === Matok Frontend - HLS Stream Player ===

let hls = null;
let statusInterval = null;

const videoPlayer = document.getElementById('videoPlayer');
const urlInput = document.getElementById('urlInput');
const startBtn = document.getElementById('startBtn');
const stopBtn = document.getElementById('stopBtn');
const loadingOverlay = document.getElementById('loadingOverlay');
const errorMsg = document.getElementById('errorMsg');
const statusState = document.getElementById('statusState');
const statusBuffer = document.getElementById('statusBuffer');
const statusFetching = document.getElementById('statusFetching');
const statusLatest = document.getElementById('statusLatest');

// === Stream Control ===

async function startStream() {
    const url = urlInput.value.trim();
    if (!url) {
        showError('Vui lòng nhập link .ts');
        return;
    }

    if (!url.includes('.ts')) {
        showError('Link phải chứa file .ts');
        return;
    }

    hideError();
    startBtn.disabled = true;
    stopBtn.disabled = false;
    showLoading(true);

    try {
        const response = await fetch('/api/start', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ url: url })
        });

        const data = await response.json();

        if (!response.ok) {
            showError(data.message || 'Lỗi không xác định');
            startBtn.disabled = false;
            stopBtn.disabled = true;
            showLoading(false);
            return;
        }

        // Bắt đầu polling trạng thái
        startStatusPolling();

        // Đợi backend buffer đủ segment rồi mới bắt đầu phát
        waitForPlayableAndStart();

    } catch (err) {
        showError('Lỗi kết nối server: ' + err.message);
        startBtn.disabled = false;
        stopBtn.disabled = true;
        showLoading(false);
    }
}

async function stopStream() {
    try {
        await fetch('/api/stop', { method: 'POST' });
    } catch (e) {
        console.error('Lỗi dừng stream:', e);
    }

    destroyPlayer();
    stopStatusPolling();

    startBtn.disabled = false;
    stopBtn.disabled = true;
    showLoading(false);

    updateStatusUI({
        state: 'Stopped',
        buffered_segments: 0,
        current_fetching: 0,
        latest_segment: 0,
        earliest_segment: 0
    });
}

// === HLS Player ===

async function waitForPlayableAndStart() {
    // Poll cho đến khi backend có trạng thái Playing
    const maxWait = 60; // max 60 giây
    let waited = 0;

    while (waited < maxWait) {
        try {
            const response = await fetch('/api/status');
            const status = await response.json();

            if (status.state === 'Playing') {
                initHlsPlayer();
                return;
            }

            if (status.state && status.state.Error) {
                showError('Lỗi: ' + status.state.Error);
                startBtn.disabled = false;
                stopBtn.disabled = true;
                showLoading(false);
                return;
            }
        } catch (e) {
            console.error('Lỗi kiểm tra trạng thái:', e);
        }

        await sleep(1000);
        waited++;
    }

    showError('Timeout: Không thể bắt đầu stream sau ' + maxWait + ' giây');
    startBtn.disabled = false;
    stopBtn.disabled = true;
    showLoading(false);
}

function initHlsPlayer() {
    // Hủy player cũ nếu có
    destroyPlayer();

    showLoading(false);

    if (Hls.isSupported()) {
        hls = new Hls({
            // Cấu hình cho live streaming mượt
            liveSyncDurationCount: 3,
            liveMaxLatencyDurationCount: 6,
            liveDurationInfinity: true,
            enableWorker: true,
            lowLatencyMode: false,
            maxBufferLength: 30,
            maxMaxBufferLength: 60,
            maxBufferSize: 60 * 1000 * 1000, // 60MB
            maxBufferHole: 0.5,
            // Retry
            manifestLoadingMaxRetry: 10,
            manifestLoadingRetryDelay: 1000,
            levelLoadingMaxRetry: 10,
            levelLoadingRetryDelay: 1000,
            fragLoadingMaxRetry: 10,
            fragLoadingRetryDelay: 1000,
        });

        hls.loadSource('/api/stream.m3u8');
        hls.attachMedia(videoPlayer);

        hls.on(Hls.Events.MANIFEST_PARSED, function() {
            console.log('HLS manifest parsed, bắt đầu phát');
            videoPlayer.play().catch(e => {
                console.log('Autoplay bị chặn, cần click để phát:', e);
            });
        });

        hls.on(Hls.Events.ERROR, function(event, data) {
            console.error('HLS Error:', data);

            if (data.fatal) {
                switch (data.type) {
                    case Hls.ErrorTypes.NETWORK_ERROR:
                        console.log('Lỗi mạng, thử phục hồi...');
                        hls.startLoad();
                        break;
                    case Hls.ErrorTypes.MEDIA_ERROR:
                        console.log('Lỗi media, thử phục hồi...');
                        hls.recoverMediaError();
                        break;
                    default:
                        console.error('Lỗi nghiêm trọng, hủy player');
                        destroyPlayer();
                        showError('Lỗi phát video. Thử dừng và phát lại.');
                        break;
                }
            }
        });

        // Sự kiện buffer
        hls.on(Hls.Events.FRAG_LOADED, function(event, data) {
            console.log('Fragment loaded:', data.frag.sn);
        });

    } else if (videoPlayer.canPlayType('application/vnd.apple.mpegurl')) {
        // Safari native HLS
        videoPlayer.src = '/api/stream.m3u8';
        videoPlayer.addEventListener('loadedmetadata', function() {
            videoPlayer.play().catch(e => {
                console.log('Autoplay bị chặn:', e);
            });
        });
    } else {
        showError('Trình duyệt không hỗ trợ HLS playback');
    }
}

function destroyPlayer() {
    if (hls) {
        hls.destroy();
        hls = null;
    }
    videoPlayer.src = '';
    videoPlayer.load();
}

// === Status Polling ===

function startStatusPolling() {
    stopStatusPolling();
    statusInterval = setInterval(pollStatus, 1000);
}

function stopStatusPolling() {
    if (statusInterval) {
        clearInterval(statusInterval);
        statusInterval = null;
    }
}

async function pollStatus() {
    try {
        const response = await fetch('/api/status');
        const status = await response.json();
        updateStatusUI(status);
    } catch (e) {
        console.error('Lỗi poll trạng thái:', e);
    }
}

function updateStatusUI(status) {
    // State
    let stateText = '';
    let stateClass = 'state-idle';

    if (typeof status.state === 'string') {
        switch (status.state) {
            case 'Idle':
                stateText = '⏸ Chờ';
                stateClass = 'state-idle';
                break;
            case 'Starting':
                stateText = '⏳ Đang khởi động...';
                stateClass = 'state-starting';
                break;
            case 'Playing':
                stateText = '▶ Đang phát';
                stateClass = 'state-playing';
                break;
            case 'Stopped':
                stateText = '⏹ Đã dừng';
                stateClass = 'state-stopped';
                break;
        }
    } else if (status.state && status.state.Error) {
        stateText = '❌ Lỗi';
        stateClass = 'state-error';
        showError(status.state.Error);
    }

    statusState.textContent = stateText;
    statusState.className = 'value ' + stateClass;

    // Buffer
    statusBuffer.textContent = status.buffered_segments + ' segments';

    // Fetching
    statusFetching.textContent = status.current_fetching || '-';

    // Latest
    statusLatest.textContent = status.latest_segment || '-';
}

// === Helpers ===

function showLoading(show) {
    if (show) {
        loadingOverlay.classList.remove('hidden');
    } else {
        loadingOverlay.classList.add('hidden');
    }
}

function showError(msg) {
    errorMsg.textContent = msg;
    errorMsg.classList.remove('hidden');
}

function hideError() {
    errorMsg.classList.add('hidden');
}

function sleep(ms) {
    return new Promise(resolve => setTimeout(resolve, ms));
}

// === Keyboard shortcut ===
urlInput.addEventListener('keypress', function(e) {
    if (e.key === 'Enter') {
        startStream();
    }
});

// === Cleanup on page unload ===
window.addEventListener('beforeunload', function() {
    destroyPlayer();
    stopStatusPolling();
});
