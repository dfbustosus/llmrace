(() => {
  const stackEl = document.getElementById('bench-stack');
  const filterBtns = document.querySelectorAll('#category-filters .filter-pill');
  const searchEl = document.getElementById('lb-search');
  const sortEl = document.getElementById('lb-sort');

  const SAFE_STUDIO_HREF_RE =
    /^\/llmrace\/studio\/(?:#(?:scenario=[a-z0-9-]+|share=v1\.[A-Za-z0-9_-]{1,12288}))?$/;

  let allBenchmarks = [];
  let activeCategory = 'all';
  let searchQuery = '';
  let sortBy = 'goodput';

  function finiteNum(val) {
    return typeof val === 'number' && Number.isFinite(val) ? val : null;
  }

  function fmtUsd(val) {
    const n = finiteNum(val);
    if (n === null || n < 0) return '—';
    if (n === 0) return '$0.00';
    if (n < 0.0001) return `$${n.toFixed(6)}`;
    if (n < 0.01) return `$${n.toFixed(5)}`;
    return `$${n.toFixed(4)}`;
  }

  function safeStudioHref(raw) {
    if (typeof raw === 'string' && SAFE_STUDIO_HREF_RE.test(raw)) {
      return `../studio/${raw.slice('/llmrace/studio/'.length)}`;
    }
    return '../studio/';
  }

  function cmpAscNullable(a, b) {
    if (a === null && b === null) return 0;
    if (a === null) return 1;
    if (b === null) return -1;
    return a - b;
  }

  function sortLanes(lanes) {
    const copy = [...lanes];
    copy.sort((a, b) => {
      if (sortBy === 'ttfb') return cmpAscNullable(finiteNum(a.ttfb_ms), finiteNum(b.ttfb_ms));
      if (sortBy === 'p95') return cmpAscNullable(finiteNum(a.p95_ms), finiteNum(b.p95_ms));
      if (sortBy === 'cost') {
        return cmpAscNullable(finiteNum(a.cost_per_pass_usd), finiteNum(b.cost_per_pass_usd));
      }
      return (finiteNum(b.goodput_tps) ?? 0) - (finiteNum(a.goodput_tps) ?? 0);
    });
    return copy;
  }

  function el(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  }

  function render() {
    if (!stackEl) return;
    stackEl.replaceChildren();

    const q = searchQuery.trim().toLowerCase();
    const visible = allBenchmarks.filter((b) => {
      if (activeCategory === 'measured') {
        if (b.provenance !== 'measured') return false;
      } else if (activeCategory !== 'all' && b.category !== activeCategory) {
        return false;
      }
      if (!q) return true;
      const lanes = Array.isArray(b.lanes) ? b.lanes : [];
      const hay = [
        b.title,
        b.hardware_tag,
        b.preset,
        b.contributor ? `@${b.contributor}` : '',
        ...lanes.map((l) => `${l.provider || ''} ${l.model || ''}`),
      ]
        .join(' ')
        .toLowerCase();
      return hay.includes(q);
    });

    if (visible.length === 0) {
      const empty = el('div', 'bench-card');
      empty.appendChild(el('p', 'mono', 'No benchmarks match the active filter.'));
      stackEl.appendChild(empty);
      return;
    }

    visible.forEach((bench) => {
      const card = el('article', 'bench-card');
      const head = el('div', 'bench-head');
      const left = el('div');
      left.appendChild(el('h2', 'bench-title', String(bench.title || 'Benchmark')));

      const meta = el('div', 'bench-meta');
      const provBadge = el(
        'span',
        bench.provenance === 'measured' ? 'badge badge-emerald' : 'badge badge-sky',
        bench.provenance === 'measured' ? 'Measured Live' : 'Reference Preset',
      );
      meta.appendChild(provBadge);
      if (bench.hardware_tag) {
        meta.appendChild(el('span', 'badge badge-muted', String(bench.hardware_tag)));
      }
      const welchP = finiteNum(bench.welch_p);
      if (welchP !== null) {
        meta.appendChild(
          el(
            'span',
            bench.significant ? 'badge badge-emerald' : 'badge badge-muted',
            `Welch p = ${welchP < 0.001 ? '<0.001' : welchP.toFixed(3)}`,
          ),
        );
      }
      if (bench.date) {
        meta.appendChild(el('span', 'badge badge-muted', String(bench.date)));
      }
      if (
        typeof bench.contributor === 'string' &&
        /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?$/.test(bench.contributor)
      ) {
        const contribLink = el('a', 'badge badge-muted', `@${bench.contributor}`);
        contribLink.href = `https://github.com/${bench.contributor}`;
        contribLink.target = '_blank';
        contribLink.rel = 'noopener noreferrer';
        meta.appendChild(contribLink);
      }
      left.appendChild(meta);
      head.appendChild(left);

      const actions = el('div', 'bench-actions');
      const copyBtn = el('button', 'btn btn-sm btn-secondary', 'Copy CLI');
      copyBtn.type = 'button';
      copyBtn.addEventListener('click', async () => {
        try {
          await navigator.clipboard.writeText(String(bench.cli_command || ''));
          copyBtn.textContent = 'Copied CLI';
          window.setTimeout(() => {
            copyBtn.textContent = 'Copy CLI';
          }, 1600);
        } catch {
          copyBtn.textContent = 'Copy failed';
        }
      });
      actions.appendChild(copyBtn);

      const studioLink = el('a', 'btn btn-sm btn-primary', 'Inspect in Studio →');
      studioLink.href = safeStudioHref(bench.studio_href);
      actions.appendChild(studioLink);

      head.appendChild(actions);
      card.appendChild(head);

      const wrap = el('div', 'table-wrap');
      const table = el('table', 'lb-table');
      const thead = el('thead');
      const headRow = el('tr');
      ['#', 'Lane', 'Goodput (tok/s)', 'TTFT', 'p95', 'Pass', '$/pass', 'Podium'].forEach(
        (col, idx) => {
          const th = el('th', idx >= 3 ? 'num' : '', col);
          headRow.appendChild(th);
        },
      );
      thead.appendChild(headRow);
      table.appendChild(thead);

      const tbody = el('tbody');
      const lanes = sortLanes(Array.isArray(bench.lanes) ? bench.lanes : []);
      const maxGp = Math.max(1, ...lanes.map((l) => finiteNum(l.goodput_tps) ?? 0));

      lanes.forEach((lane, idx) => {
        const tr = el('tr');
        const rankCell = el('td', '', `#${idx + 1}`);
        if (idx === 0) rankCell.style.color = 'var(--emerald)';
        tr.appendChild(rankCell);

        const laneCell = el('td');
        const provSpan = el('strong', '', String(lane.provider || 'unknown'));
        const modelDiv = el('div', '', String(lane.model || ''));
        modelDiv.style.fontSize = '11px';
        modelDiv.style.color = 'var(--ink-3)';
        laneCell.appendChild(provSpan);
        laneCell.appendChild(modelDiv);
        tr.appendChild(laneCell);

        const gp = finiteNum(lane.goodput_tps);
        const barCell = el('td', 'bar-cell');
        const barWrap = el('div', 'mini-bar-wrap');
        const track = el('div', 'mini-track');
        const fill = el('div', idx === 0 ? 'mini-fill win' : 'mini-fill');
        const pct = gp !== null && gp > 0 ? Math.max(4, Math.min(100, (gp / maxGp) * 100)) : 0;
        fill.style.width = `${pct.toFixed(1)}%`;
        track.appendChild(fill);
        barWrap.appendChild(track);
        const gpText = el('span', '', gp !== null ? gp.toFixed(1) : '—');
        gpText.style.minWidth = '54px';
        gpText.style.textAlign = 'right';
        if (idx === 0 && gp !== null) gpText.style.color = 'var(--emerald)';
        barWrap.appendChild(gpText);
        barCell.appendChild(barWrap);
        tr.appendChild(barCell);

        const ttfbVal = finiteNum(lane.ttfb_ms);
        const ttfbCell = el('td', 'num', ttfbVal !== null ? `${Math.round(ttfbVal)} ms` : '—');
        if (ttfbVal !== null) ttfbCell.style.color = 'var(--amber)';
        tr.appendChild(ttfbCell);

        const p95Val = finiteNum(lane.p95_ms);
        tr.appendChild(el('td', 'num', p95Val !== null ? `${Math.round(p95Val)} ms` : '—'));

        const passRate = finiteNum(lane.pass_rate);
        const passCell = el('td', 'num', String(lane.pass_text || '—'));
        if (passRate !== null && passRate < 1) {
          passCell.style.color = 'var(--rose)';
        } else if (passRate === 1) {
          passCell.style.color = 'var(--emerald)';
        }
        tr.appendChild(passCell);

        tr.appendChild(el('td', 'num', fmtUsd(lane.cost_per_pass_usd)));

        const podiumVal = finiteNum(lane.podium);
        const podiumCell = el('td', 'num', podiumVal !== null ? podiumVal.toFixed(1) : '—');
        if (idx === 0 && podiumVal !== null) podiumCell.style.color = 'var(--emerald)';
        tr.appendChild(podiumCell);

        tbody.appendChild(tr);
      });

      table.appendChild(tbody);
      wrap.appendChild(table);
      card.appendChild(wrap);

      if (bench.verdict) {
        card.appendChild(el('p', 'verdict-note', String(bench.verdict)));
      }

      stackEl.appendChild(card);
    });
  }

  filterBtns.forEach((btn) => {
    btn.addEventListener('click', () => {
      activeCategory = btn.getAttribute('data-cat') || 'all';
      filterBtns.forEach((b) => b.classList.toggle('active', b === btn));
      render();
    });
  });

  if (searchEl) {
    searchEl.addEventListener('input', () => {
      searchQuery = searchEl.value || '';
      render();
    });
  }

  if (sortEl) {
    sortEl.addEventListener('change', () => {
      sortBy = sortEl.value || 'goodput';
      render();
    });
  }

  fetch('../data/leaderboard.json')
    .then((r) => {
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      return r.json();
    })
    .then((data) => {
      allBenchmarks = Array.isArray(data?.benchmarks) ? data.benchmarks : [];
      render();
    })
    .catch(() => {
      if (stackEl) {
        stackEl.replaceChildren();
        const err = el('div', 'bench-card');
        err.appendChild(el('p', 'mono', 'Failed loading leaderboard.json.'));
        stackEl.appendChild(err);
      }
    });
})();
