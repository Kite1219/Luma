(() => {
  'use strict';

  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');

  /* ── 1. Mobile navigation drawer ───────────────────────────────── */
  const menuBtn = document.getElementById('menu-toggle');
  const mobileNav = document.getElementById('mobile-nav');
  if (menuBtn && mobileNav) {
    const iconOpen = menuBtn.querySelector('[data-icon="open"]');
    const iconClose = menuBtn.querySelector('[data-icon="close"]');
    const setMenu = (open) => {
      menuBtn.setAttribute('aria-expanded', String(open));
      mobileNav.hidden = !open;
      if (iconOpen && iconClose) {
        iconOpen.style.display = open ? 'none' : 'block';
        iconClose.style.display = open ? 'block' : 'none';
      }
    };
    menuBtn.addEventListener('click', () => {
      setMenu(menuBtn.getAttribute('aria-expanded') !== 'true');
    });
    mobileNav.querySelectorAll('a').forEach((link) => {
      link.addEventListener('click', () => setMenu(false));
    });
    document.addEventListener('keydown', (e) => {
      if (e.key === 'Escape' && menuBtn.getAttribute('aria-expanded') === 'true') {
        setMenu(false);
        menuBtn.focus();
      }
    });
    window.matchMedia('(min-width: 900px)').addEventListener('change', (mq) => {
      if (mq.matches) setMenu(false);
    });
  }

  /* ── 2. Hero Moonrise live preview play / pause ────────────────── */
  const heroVideo = document.getElementById('hero-video');
  const videoToggle = document.getElementById('video-toggle');
  if (heroVideo && videoToggle) {
    const toggleLabel = videoToggle.querySelector('.toggle-label');
    const iconPause = videoToggle.querySelector('[data-icon="pause"]');
    const iconPlay = videoToggle.querySelector('[data-icon="play"]');
    let userPaused = reducedMotion.matches;

    const syncVideoBtn = () => {
      const playing = !heroVideo.paused && !heroVideo.ended;
      videoToggle.setAttribute('aria-pressed', String(playing));
      videoToggle.setAttribute('aria-label', playing ? 'Pause Moonrise preview' : 'Play Moonrise preview');
      if (toggleLabel) toggleLabel.textContent = playing ? 'Pause' : 'Play';
      if (iconPause && iconPlay) {
        iconPause.style.display = playing ? 'block' : 'none';
        iconPlay.style.display = playing ? 'none' : 'block';
      }
    };

    const safePlay = () => {
      const p = heroVideo.play();
      if (p && typeof p.catch === 'function') p.catch(() => syncVideoBtn());
    };

    if (reducedMotion.matches) {
      heroVideo.removeAttribute('autoplay');
      heroVideo.pause();
    } else {
      safePlay();
    }
    syncVideoBtn();

    videoToggle.addEventListener('click', () => {
      if (heroVideo.paused) {
        userPaused = false;
        safePlay();
      } else {
        userPaused = true;
        heroVideo.pause();
      }
      syncVideoBtn();
    });

    heroVideo.addEventListener('play', syncVideoBtn);
    heroVideo.addEventListener('pause', syncVideoBtn);

    reducedMotion.addEventListener('change', (mq) => {
      if (mq.matches) {
        userPaused = true;
        heroVideo.pause();
      }
      syncVideoBtn();
    });

    if ('IntersectionObserver' in window) {
      const io = new IntersectionObserver((entries) => {
        entries.forEach((entry) => {
          if (entry.isIntersecting) {
            if (!userPaused && !reducedMotion.matches) safePlay();
          } else if (!heroVideo.paused) {
            heroVideo.pause();
          }
        });
      }, { threshold: 0.08 });
      io.observe(heroVideo);
    }
  }

  /* ── 3. Reusable accessible pill tablist helper ────────────────── */
  function initTablist(railId, onSelect) {
    const rail = document.getElementById(railId);
    if (!rail) return;
    const tabs = Array.from(rail.querySelectorAll('[role="tab"]'));
    if (!tabs.length) return;

    const activate = (nextTab, focusTab) => {
      tabs.forEach((tab) => {
        const selected = tab === nextTab;
        tab.setAttribute('aria-selected', String(selected));
        tab.tabIndex = selected ? 0 : -1;
        const panelId = tab.getAttribute('aria-controls');
        const panel = panelId ? document.getElementById(panelId) : null;
        if (panel) {
          panel.hidden = !selected;
          if (selected) {
            panel.classList.remove('is-entering');
            void panel.offsetWidth;
            panel.classList.add('is-entering');
          }
        }
      });
      if (focusTab) nextTab.focus();
      if (typeof onSelect === 'function') onSelect(nextTab);
    };

    tabs.forEach((tab, idx) => {
      tab.addEventListener('click', () => activate(tab, false));
      tab.addEventListener('keydown', (e) => {
        let target = null;
        if (e.key === 'ArrowRight') target = tabs[(idx + 1) % tabs.length];
        else if (e.key === 'ArrowLeft') target = tabs[(idx - 1 + tabs.length) % tabs.length];
        else if (e.key === 'Home') target = tabs[0];
        else if (e.key === 'End') target = tabs[tabs.length - 1];
        if (target) {
          e.preventDefault();
          activate(target, true);
        }
      });
    });
  }

  const previewTitle = document.getElementById('preview-rail-title');
  const previewMeta = document.getElementById('preview-rail-meta');
  initTablist('preview-tablist', (tab) => {
    if (previewTitle && tab.dataset.title) previewTitle.textContent = tab.dataset.title;
    if (previewMeta && tab.dataset.meta) previewMeta.textContent = tab.dataset.meta;
  });

  const modeTitle = document.getElementById('mode-rail-title');
  const modeMeta = document.getElementById('mode-rail-meta');
  initTablist('mode-tablist', (tab) => {
    if (modeTitle && tab.dataset.title) modeTitle.textContent = tab.dataset.title;
    if (modeMeta && tab.dataset.meta) modeMeta.textContent = tab.dataset.meta;
  });

  /* ── 4. Accessible FAQ accordion ───────────────────────────────── */
  document.querySelectorAll('.faq-trigger').forEach((trigger) => {
    trigger.addEventListener('click', () => {
      const expanded = trigger.getAttribute('aria-expanded') === 'true';
      const panelId = trigger.getAttribute('aria-controls');
      const panel = panelId ? document.getElementById(panelId) : null;
      trigger.setAttribute('aria-expanded', String(!expanded));
      if (panel) panel.classList.toggle('is-open', !expanded);
    });
  });

  /* ── 5. Copy PowerShell SHA-256 verification command ───────────── */
  const copyBtn = document.getElementById('copy-sha-btn');
  const cmdEl = document.getElementById('sha-command');
  const copyStatus = document.getElementById('copy-status');
  if (copyBtn && cmdEl) {
    const label = copyBtn.querySelector('.copy-label');
    const iconCopy = copyBtn.querySelector('[data-icon="copy"]');
    const iconDone = copyBtn.querySelector('[data-icon="check"]');
    let resetTimer = 0;

    const showCopied = () => {
      if (label) label.textContent = 'Copied';
      if (iconCopy && iconDone) {
        iconCopy.style.display = 'none';
        iconDone.style.display = 'block';
      }
      if (copyStatus) copyStatus.textContent = 'SHA-256 verification command copied to clipboard.';
      window.clearTimeout(resetTimer);
      resetTimer = window.setTimeout(() => {
        if (label) label.textContent = 'Copy';
        if (iconCopy && iconDone) {
          iconCopy.style.display = 'block';
          iconDone.style.display = 'none';
        }
        if (copyStatus) copyStatus.textContent = '';
      }, 2200);
    };

    const fallbackCopy = (text) => {
      const ta = document.createElement('textarea');
      ta.value = text;
      ta.setAttribute('readonly', '');
      ta.style.position = 'fixed';
      ta.style.opacity = '0';
      document.body.appendChild(ta);
      ta.select();
      let ok = false;
      try { ok = document.execCommand('copy'); } catch (_) { ok = false; }
      document.body.removeChild(ta);
      return ok;
    };

    copyBtn.addEventListener('click', () => {
      const text = cmdEl.textContent.trim();
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(text).then(showCopied).catch(() => {
          if (fallbackCopy(text)) showCopied();
          else if (copyStatus) copyStatus.textContent = 'Select the command manually to copy.';
        });
      } else if (fallbackCopy(text)) {
        showCopied();
      } else if (copyStatus) {
        copyStatus.textContent = 'Select the command manually to copy.';
      }
    });
  }
})();
