(() => {
  const COMMANDS = {
    uvx: 'uvx llmrace --demo',
    brew: 'brew install dfbustosus/tap/llmrace && llmrace --demo',
    cargo: 'cargo binstall llmrace && llmrace --demo',
    docker: 'docker run --rm -e OPENAI_API_KEY ghcr.io/dfbustosus/llmrace openai -n 5 --card',
    action: 'uses: dfbustosus/llmrace-action@v1 # sticky PR comment + Welch CI gate',
    mcp: 'claude mcp add llmrace -- uvx llmrace --mcp',
  };

  const cmdEl = document.getElementById('install-cmd');
  const copyBtn = document.getElementById('copy-install-btn');
  const tabs = document.querySelectorAll('.install-tab');

  tabs.forEach((tab) => {
    tab.addEventListener('click', () => {
      const ch = tab.getAttribute('data-channel');
      if (!ch || !Object.prototype.hasOwnProperty.call(COMMANDS, ch)) return;
      tabs.forEach((t) => {
        const active = t === tab;
        t.classList.toggle('active', active);
        t.setAttribute('aria-selected', active ? 'true' : 'false');
      });
      if (cmdEl) cmdEl.textContent = COMMANDS[ch];
      if (copyBtn) copyBtn.textContent = 'Copy';
    });
  });

  if (copyBtn && cmdEl) {
    copyBtn.addEventListener('click', async () => {
      try {
        await navigator.clipboard.writeText(cmdEl.textContent || '');
        copyBtn.textContent = 'Copied';
        window.setTimeout(() => {
          copyBtn.textContent = 'Copy';
        }, 1600);
      } catch {
        copyBtn.textContent = 'Select';
      }
    });
  }

  const replayBtn = document.getElementById('replay-hero-btn');
  const rows = document.querySelectorAll('#hero-lanes .lane-row');
  if (replayBtn && rows.length > 0) {
    replayBtn.addEventListener('click', () => {
      rows.forEach((row) => {
        const ttftBar = row.querySelector('.track-ttft');
        const genBar = row.querySelector('.track-gen');
        if (ttftBar) ttftBar.style.width = '0%';
        if (genBar) genBar.style.width = '0%';
      });
      window.setTimeout(() => {
        rows.forEach((row, idx) => {
          const ttft = row.getAttribute('data-ttft') || '15';
          const gen = row.getAttribute('data-gen') || '40';
          window.setTimeout(() => {
            const ttftBar = row.querySelector('.track-ttft');
            const genBar = row.querySelector('.track-gen');
            if (ttftBar) ttftBar.style.width = `${ttft}%`;
            if (genBar) genBar.style.width = `${gen}%`;
          }, idx * 140);
        });
      }, 90);
    });
  }
})();
