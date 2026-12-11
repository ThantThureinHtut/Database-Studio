async function runDesktopChecks() {
  const report = await verifyDataStudio();
  if (!report.ok) return report;

  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const get = id => document.getElementById(id);
  const round = duration => Math.round(duration * 100) / 100;
  const nativeFrame = window.requestAnimationFrame;
  const nextFrame = (timeoutMs) => new Promise(resolve => {
    const frame = nativeFrame.call(window, timestamp => {
      clearTimeout(timeout);
      resolve(timestamp);
    });
    const timeout = setTimeout(() => {
      cancelAnimationFrame(frame);
      resolve(null);
    }, timeoutMs);
  });
  try {
    assert(typeof window.webkit?.messageHandlers?.saveDraft?.postMessage === "function",
      "The native Save File handler is missing");
    assert(typeof window.webkit?.messageHandlers?.uiAppearance?.postMessage === "function",
      "The native appearance handler is missing");
    report.checks.push("Native save and appearance handlers are available");

    const policy = document.querySelector('meta[http-equiv="Content-Security-Policy"]')?.content;
    assert(policy?.includes("connect-src 'none'"), "Local-only content policy is missing");
    report.checks.push("Local-only content policy is present");

    const openStart = performance.now();
    document.querySelector(".explorer-heading button").click();
    assert(get("connect").open, "Connection dialog did not open");
    const dialogMilliseconds = performance.now() - openStart;
    fields.engine.value = "PostgreSQL";
    fields.engine.dispatchEvent(new Event("change"));
    fields.profile.value = "Performance fixture";
    fields.environment.value = "Local / Test";
    profileForm.requestSubmit();
    assert(connected, "Performance fixture did not open");
    show("sql");
    get("query-text").value = "SELECT * FROM customers;";
    const beforeGrid = performance.now();
    runQuery();
    const queryGridMilliseconds = performance.now() - beforeGrid;
    const grid = get("query-grid");
    let header = grid.querySelector("thead");
    let body = grid.querySelector("tbody");
    const total = Number(grid.querySelector("table").getAttribute("aria-rowcount")) - 1;
    assert(total >= 10000, "Large fixture did not load");
    assert(grid.clientHeight > 0 && grid.scrollHeight > grid.clientHeight,
      "The rendered fixture grid is not scrollable");
    let maxRenderedRows = body.querySelectorAll("tr[aria-rowindex]").length;
    let timestamp = await nextFrame(250);
    const intervals = [];
    const maxScroll = grid.scrollHeight - grid.clientHeight;
    if (timestamp !== null) {
      for (let index = 1; index <= 60; index++) {
        grid.scrollTop = Math.round(maxScroll * index / 60);
        const nextTimestamp = await nextFrame(100);
        if (nextTimestamp === null) break;
        intervals.push(nextTimestamp - timestamp);
        timestamp = nextTimestamp;
        maxRenderedRows = Math.max(maxRenderedRows, body.querySelectorAll("tr[aria-rowindex]").length);
      }
      if (intervals.length === 60 && await nextFrame(100) === null) intervals.length = 0;
    }

    if (intervals.length !== 60) {
      // The display clock is unavailable. Drive the same listener and draw
      // callback explicitly so this still checks virtual scrolling correctness.
      intervals.length = 0;
      runQuery();
      header = grid.querySelector("thead");
      body = grid.querySelector("tbody");
      let draw;
      window.requestAnimationFrame = callback => { draw = callback; };
      try {
        for (let index = 1; index <= 60; index++) {
          grid.scrollTop = Math.round(maxScroll * index / 60);
          grid.dispatchEvent(new Event("scroll"));
          const paint = draw;
          draw = undefined;
          paint?.(performance.now());
          maxRenderedRows = Math.max(maxRenderedRows, body.querySelectorAll("tr[aria-rowindex]").length);
        }
      } finally {
        window.requestAnimationFrame = nativeFrame;
      }
    }
    assert(Number(body.lastElementChild.getAttribute("aria-rowindex")) === total + 1,
      "Virtual scrolling did not show the last row");
    assert(grid.querySelector("thead") === header && maxRenderedRows < 40,
      "Virtual scrolling replaced the sticky header or rendered too many rows");
    report.checks.push("Large fixture scrolls to the last row with a bounded DOM");
    intervals.sort((a, b) => a - b);
    report.performance = {
      dialogMilliseconds: round(dialogMilliseconds),
      queryGridMilliseconds: round(queryGridMilliseconds),
      scrollP95Milliseconds: intervals.length
        ? round(intervals[Math.ceil(intervals.length * .95) - 1]) : null,
      totalRows: total,
      maxRenderedRows,
      scrollFrames: intervals.length,
    };
  } catch (error) {
    report.ok = false;
    report.error = error.message;
  }
  return report;
}
