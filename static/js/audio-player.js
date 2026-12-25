/* Minimal Audio & HTMX Event Bridge for Iqra Digital Mushaf */
(function () {
  const player = new Audio();
  let autoPlayRunning = false;
  let autoPlayToken = 0;
  let toastTimer = null;

  window.IQRA_AUDIO_SPEED = parseFloat(document.documentElement.dataset.audioSpeed || '1.0');
  window.IQRA_AUDIO_STYLE = document.documentElement.dataset.audioStyle || 'id_male';

  function showToast(msg) {
    const el = document.getElementById('toast-pill');
    if (!el || !msg) return;
    el.textContent = msg;
    el.classList.add('show');
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => el.classList.remove('show'), 2200);
  }

  function clearPlayingHighlights() {
    document.querySelectorAll('.iqra-block.is-playing, .iqra-block.is-active').forEach((el) => {
      el.classList.remove('is-playing', 'is-active');
    });
  }

  function stopPlayback() {
    autoPlayRunning = false;
    autoPlayToken += 1;
    player.pause();
    player.currentTime = 0;
    if ('speechSynthesis' in window) {
      window.speechSynthesis.cancel();
    }
    clearPlayingHighlights();
    updateAutoPlayButton(false);
  }

  function updateAutoPlayButton(playing) {
    const btn = document.getElementById('btn-autoplay-page');
    if (!btn) return;
    btn.dataset.playing = playing ? '1' : '0';
    btn.innerHTML = playing
      ? '<span>⏹</span> <span class="btn-label-hide-sm">Hentikan</span>'
      : '<span>▶</span> <span class="btn-label-hide-sm">Putar 1 Halaman</span>';
  }

  function speakFallback(ttsText, speed) {
    return new Promise((resolve) => {
      if (!('speechSynthesis' in window) || !ttsText) {
        resolve();
        return;
      }
      window.speechSynthesis.cancel();
      const u = new SpeechSynthesisUtterance(ttsText);
      u.lang = window.IQRA_AUDIO_STYLE === 'ar_qari' ? 'ar-SA' : 'id-ID';
      u.rate = Math.max(0.6, Math.min(1.2, speed || 0.9));
      u.onend = () => resolve();
      u.onerror = () => resolve();
      window.speechSynthesis.speak(u);
    });
  }

  function playUrlOrFallback(url, ttsText, blockEl, speed) {
    return new Promise((resolve) => {
      clearPlayingHighlights();
      if (blockEl) {
        blockEl.classList.add('is-playing');
        blockEl.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
      }

      if (!url) {
        speakFallback(ttsText, speed).then(() => {
          if (blockEl) blockEl.classList.remove('is-playing');
          resolve();
        });
        return;
      }

      let settled = false;
      const done = () => {
        if (settled) return;
        settled = true;
        if (blockEl) blockEl.classList.remove('is-playing');
        resolve();
      };

      player.onended = done;
      player.onerror = () => {
        speakFallback(ttsText, speed).then(done);
      };

      player.src = url;
      player.playbackRate = speed || window.IQRA_AUDIO_SPEED || 1.0;
      const playPromise = player.play();
      if (playPromise && typeof playPromise.catch === 'function') {
        playPromise.catch(() => {
          speakFallback(ttsText, speed).then(done);
        });
      }
    });
  }

  window.iqraPlaySingle = function (url, ttsText, el) {
    stopPlayback();
    playUrlOrFallback(url, ttsText, el, window.IQRA_AUDIO_SPEED);
  };

  window.iqraToggleAutoPlay = async function () {
    if (autoPlayRunning) {
      stopPlayback();
      return;
    }
    const blocks = Array.from(document.querySelectorAll('.iqra-block'));
    if (!blocks.length) return;

    autoPlayRunning = true;
    const myToken = ++autoPlayToken;
    updateAutoPlayButton(true);

    for (const blk of blocks) {
      if (!autoPlayRunning || myToken !== autoPlayToken) break;
      const url = blk.dataset.audioUrl;
      const tts = blk.dataset.tts;
      await playUrlOrFallback(url, tts, blk, window.IQRA_AUDIO_SPEED);
      if (!autoPlayRunning || myToken !== autoPlayToken) break;
      await new Promise((r) => setTimeout(r, 180));
    }

    if (myToken === autoPlayToken) {
      autoPlayRunning = false;
      clearPlayingHighlights();
      updateAutoPlayButton(false);
    }
  };

  window.iqraToggleFullscreen = function () {
    if (!document.fullscreenElement) {
      document.documentElement.requestFullscreen?.().catch(() => {});
    } else {
      document.exitFullscreen?.().catch(() => {});
    }
  };

  // HTMX Event Listeners from Server HX-Trigger Headers
  document.body.addEventListener('iqraSettingsUpdated', function (evt) {
    const detail = evt.detail || {};
    if (detail.theme) {
      document.documentElement.dataset.theme = detail.theme;
    }
    if (detail.font_scale) {
      document.documentElement.dataset.fontScale = String(detail.font_scale);
    }
    if (detail.audio_speed) {
      window.IQRA_AUDIO_SPEED = parseFloat(detail.audio_speed);
      document.documentElement.dataset.audioSpeed = String(detail.audio_speed);
    }
    if (detail.audio_style) {
      window.IQRA_AUDIO_STYLE = detail.audio_style;
      document.documentElement.dataset.audioStyle = detail.audio_style;
    }
  });

  document.body.addEventListener('iqraToast', function (evt) {
    const msg = typeof evt.detail === 'string' ? evt.detail : evt.detail?.value;
    showToast(msg);
  });

  document.body.addEventListener('iqraPlayAudio', function (evt) {
    const d = evt.detail || {};
    const el = d.blockId ? document.getElementById('block-' + d.blockId) : null;
    stopPlayback();
    playUrlOrFallback(d.url, d.tts, el, d.speed || window.IQRA_AUDIO_SPEED);
  });

  // Inject CSRF token on all HTMX requests
  document.addEventListener('htmx:configRequest', function (evt) {
    const meta = document.querySelector('meta[name="csrf-token"]');
    if (meta && meta.content) {
      evt.detail.headers['X-CSRFToken'] = meta.content;
    }
  });

  // Re-initialize Alpine.js safely after every HTMX swap (if Alpine is present)
  function initAlpineTreeSafely(el) {
    if (window.Alpine && typeof window.Alpine.initTree === 'function') {
      try {
        window.Alpine.initTree(el || document.body);
      } catch (e) {}
    }
  }
  document.addEventListener('htmx:load', function (evt) {
    initAlpineTreeSafely(evt.detail && evt.detail.elt);
  });
  document.addEventListener('htmx:afterSwap', function (evt) {
    initAlpineTreeSafely(evt.detail && evt.detail.target);
  });

  // Layer 1 shell hydration error and timeout fallback
  function renderShellError(msg) {
    const shell = document.getElementById('app-shell');
    if (!shell) return;
    shell.innerHTML =
      '<div class="shell-loader"><div class="shell-error-box">' +
      '<div class="shell-loader-badge">اقرأ</div>' +
      '<div class="shell-loader-text">' + msg + '</div>' +
      '<button type="button" class="pill-btn pill-btn-primary" data-iqra-action="reload-shell">Muat Ulang</button>' +
      '</div></div>';
  }

  document.addEventListener('htmx:responseError', function (evt) {
    if (evt.detail && evt.detail.target && evt.detail.target.id === 'app-shell') {
      renderShellError('Gagal memuat halaman. Silakan coba lagi.');
    }
  });
  document.addEventListener('htmx:sendError', function (evt) {
    if (evt.detail && evt.detail.target && evt.detail.target.id === 'app-shell') {
      renderShellError('Koneksi terputus saat memuat aplikasi.');
    }
  });
  setTimeout(function () {
    const loader = document.getElementById('shell-initial-loader');
    if (loader) {
      renderShellError('Waktu muat habis. Periksa koneksi Anda.');
    }
  }, 8000);

  // Delegated UI actions (CSP-safe, no inline onclick handlers)
  document.addEventListener('click', function (evt) {
    const backdrop = evt.target.closest('[data-backdrop-close]');
    if (backdrop && evt.target === backdrop) {
      const mode = backdrop.dataset.backdropClose;
      if (mode === 'ack') {
        htmx.ajax('POST', '/hx/tribute/ack', { target: '#modal-container', swap: 'innerHTML' });
      } else {
        htmx.ajax('GET', '/hx/close-modal', { target: '#modal-container', swap: 'innerHTML' });
      }
      return;
    }

    const playBtn = evt.target.closest('[data-play-url]');
    if (playBtn) {
      window.iqraPlaySingle(playBtn.dataset.playUrl, playBtn.dataset.playTts || '', playBtn);
      return;
    }

    const actionBtn = evt.target.closest('[data-iqra-action]');
    if (actionBtn) {
      if (actionBtn.dataset.iqraAction === 'fullscreen') {
        window.iqraToggleFullscreen();
      } else if (actionBtn.dataset.iqraAction === 'autoplay') {
        window.iqraToggleAutoPlay();
      } else if (actionBtn.dataset.iqraAction === 'reload-shell') {
        window.location.reload();
      }
    }
  });

  // Stop audio and close drawer/modal when navigating via HTMX
  document.body.addEventListener('htmx:beforeSwap', function (evt) {
    if (evt.detail.target && evt.detail.target.id === 'main-content') {
      stopPlayback();
      const modalContainer = document.getElementById('modal-container');
      if (modalContainer && modalContainer.innerHTML.trim() !== '') {
        modalContainer.innerHTML = '';
      }
    }
  });

  // Close modal/drawer with Escape key
  document.addEventListener('keydown', function (evt) {
    if (evt.key === 'Escape') {
      const modalContainer = document.getElementById('modal-container');
      if (modalContainer && modalContainer.innerHTML.trim() !== '') {
        modalContainer.innerHTML = '';
      }
    }
  });

  // Register Service Worker for offline-ready PWA
  if ('serviceWorker' in navigator) {
    window.addEventListener('load', function () {
      navigator.serviceWorker.register('/sw.js').catch(() => {});
    });
  }
})();
