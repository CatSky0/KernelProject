"use strict";

const $ = (id) => document.getElementById(id);
const view = { page: "schedule", cursor: 0, clock: 0, playing: false, generation: 0 };
const color = { RUN: "#78ded1", READY: "#82a9f5", blocked: "#eca76d" };
const ms = (ticks) => ticks * 1000 / view.capture.metadata.hz;
const roleTags = { 31: "周期采集", 32: "数据处理", 33: "结果输出", 34: "后台计算", 47: "前台查询" };
const waits = { BLOCK: "等待子进程", SLEEP: "定时休眠", PIPE_READ_BLOCK: "等待管道可读", PIPE_WRITE_BLOCK: "等待管道可写" };
const number = (value) => new Intl.NumberFormat("zh-CN", { maximumFractionDigits: 3 }).format(value);

function node(tag, value, css) {
  const element = document.createElement(tag);
  if (value !== undefined) element.textContent = value;
  if (css) element.className = css;
  return element;
}

function fail(error) {
  $("error").textContent = error.message;
  $("error").hidden = false;
}

async function fetchJson(path) {
  const response = await fetch(path);
  if (!response.ok) throw new Error("无法加载 " + path + " (" + response.status + ")");
  return response.json();
}

function seek(cursor) {
  view.cursor = Math.min(Math.max(0, cursor), view.capture.events.length);
  view.clock = view.capture.events[view.cursor - 1]?.[1] || 0;
  render();
}

function pause() {
  view.playing = false;
  cancelAnimationFrame(view.frame);
  $("play").textContent = "播放";
}

function setCapture(index) {
  pause();
  view.capture = view.replay.captures[index];
  const taskPicker = $("task");
  taskPicker.replaceChildren(new Option("全部任务", ""));
  for (const task of view.capture.tasks) {
    taskPicker.add(new Option("T" + task.id + " / PID " + task.pid, task.id));
  }
  $("position").max = view.capture.events.length;
  seek(0);
}

function loadReplay(replay) {
  if (!Array.isArray(replay.captures) || !replay.captures.length
      || replay.captures.some((c) => !c.metadata || !Array.isArray(c.events)
        || !Array.isArray(c.intervals) || !Array.isArray(c.tasks) || !Array.isArray(c.errors)
        || (c.status === "complete" && !(c.metadata.hz > 0)))) {
    throw new Error("请导入 visualization/replay.py 生成的回放 JSON。");
  }
  $("error").hidden = true;
  view.replay = replay;
  const capturePicker = $("capture");
  capturePicker.replaceChildren();
  replay.captures.forEach((capture, index) => {
    capturePicker.add(new Option((index + 1) + " · " + capture.status, index));
  });
  setCapture(0);
}

function tick(now) {
  if (!view.playing) return;
  const events = view.capture.events;
  // At 1×, one virtual millisecond takes eight milliseconds on screen.
  const elapsed = Math.min(now - view.lastFrame, 100);
  view.lastFrame = now;
  view.clock += elapsed * Number($("speed").value) * view.capture.metadata.hz / 8000;
  const before = view.cursor;
  while (view.cursor < events.length && events[view.cursor][1] <= view.clock) view.cursor++;
  if (before !== view.cursor) render();
  if (view.cursor < events.length) view.frame = requestAnimationFrame(tick);
  else pause();
}

function replayState() {
  const tasks = new Map();
  const roles = new Map();
  const pipes = new Map();
  const progress = new Map();
  let budget;
  let generated = 0, completed = 0, queries = 0;
  for (let i = 0; i < view.cursor; i++) {
    const [, , pid, id, kind, level, arg0, arg1] = view.capture.events[i];
    if (!tasks.has(id)) tasks.set(id, { id, pid, level, status: "CREATE" });
    const task = tasks.get(id);
    if (["READY", "DISPATCH", "PROMOTE", "DEMOTE"].includes(kind)) task.level = level;
    if (kind === "READY") task.status = "READY";
    if (kind === "DISPATCH") task.status = "RUNNING";
    if (kind === "EXIT" || kind === "REAP") task.status = kind;
    if (waits[kind]) {
      task.status = "BLOCKED";
      task.reason = waits[kind];
    }
    if (["WAKEUP", "SLEEP_WAKE", "PIPE_WAKE"].includes(kind)) task.status = "WAKEUP";
    if (["PREEMPT", "YIELD", "DEMOTE"].includes(kind)) task.status = kind;
    if (["SLEEP", "SLEEP_WAKE", "PIPE_READ_BLOCK", "PIPE_WRITE_BLOCK", "PIPE_WAKE", "WAIT_WAKE"].includes(kind)) {
      budget = { id, kind, ticks: arg1 };
    }
    if (!view.replay.gateway) continue;
    if (kind === "MARK") {
      if (roleTags[arg0]) roles.set(id, roleTags[arg0]);
      if (arg0 === 35) progress.set(id, arg1);
      if (arg0 === 36) generated++;
      if (arg0 === 42) completed++;
      if (arg0 === 49) queries++;
    }
    if (kind === "PIPE_CREATE") pipes.set(arg0, { capacity: arg1, bytes: 0 });
    const pipe = pipes.get(arg0);
    if (pipe && kind === "PIPE_IO") pipe.bytes += Math.floor(arg1 / 2) * (arg1 % 2 ? 1 : -1);
    if (pipe && kind === "PIPE_FREE") pipe.freed = true;
  }
  return { tasks, roles, pipes, progress, generated, completed, queries, budget };
}

function describe(event) {
  const [, , , , kind, level, a, b] = event;
  if (kind === "PREEMPT") return {1: "周期 tick 抢占", 2: "CPU 配额耗尽", 3: "更高优先级就绪"}[a];
  if (kind === "DEMOTE" || kind === "PROMOTE") return "Q" + a + " → Q" + level;
  if (kind === "BLOCK") return waits[kind] + (a < 0 ? " · 任意子进程" : " · PID " + a);
  if (kind === "WAKEUP") return "子进程 T" + a + " 已退出 · PID " + b;
  if (kind === "PIPE_IO") return "Pipe #" + a + " · " + (b % 2 ? "写入 " : "读取 ") + Math.floor(b / 2) + " 字节";
  if (kind === "PIPE_CREATE") return "Pipe #" + a + " · 容量 " + b + " 字节";
  if (kind === "PIPE_CLOSE") return "Pipe #" + a + (b ? " · 关闭写端" : " · 关闭读端");
  if (kind === "PIPE_FREE") return "Pipe #" + a + " · 释放";
  if (waits[kind] && kind.startsWith("PIPE")) return waits[kind] + " · Pipe #" + a;
  if (kind === "PIPE_WAKE") return "管道条件变化 · Pipe #" + a;
  if (kind === "SLEEP") return "绝对时间休眠 · 截止计数 " + a;
  if (kind === "SLEEP_WAKE") return "定时截止 · 唤醒";
  if (kind === "SLEEP_RETURN") return "重新派发后从休眠返回";
  if (kind === "EXIT") return "退出码 " + a;
  if (kind === "REAP") return "由 T" + a + " 回收";
  if (kind === "CREATE") return "父任务 T" + a;
  if (kind === "READY") return "进入 Q" + level;
  if (kind === "DISPATCH") return "从 Q" + level + " 派发";
  if (kind === "MARK") return (view.replay.gateway && roleTags[a] ? roleTags[a] + " · " : "应用标记 ") + a + " / " + b;
  return "arg0=" + a + " · arg1=" + b;
}

function facts(target, rows) {
  target.replaceChildren(...rows.map(([label, value]) => {
    const item = node("div", undefined, "fact");
    item.append(node("small", label), node("strong", value));
    return item;
  }));
}

function renderOverview(counts) {
  facts($("facts"), [
    ["指令集与虚拟内存", "RV64 / Sv39"], ["目标环境", "QEMU virt · 单核"],
    ["日志内核版本", view.replay.kernelVersion || "未知"],
    ["日志调度策略", view.capture.metadata.policy || "未知"],
    ["捕获任务数", view.capture.tasks.length], ["当前观测运行 / 就绪 / 阻塞", counts.join(" / ")],
  ]);
  const resources = $("resources");
  resources.replaceChildren();
  for (const [when, snapshot] of Object.entries(view.replay.resourceSnapshots || {})) {
    resources.append(node("p", (when === "before" ? "运行前 · " : "运行后 · ") + snapshot, "source"));
  }
  if (!resources.children.length) resources.append(node("p", "该日志没有网关资源快照。", "note"));
}

function drawTimeline() {
  const canvas = $("timeline");
  const ctx = canvas.getContext("2d");
  const selected = Number($("task").value);
  const capture = view.capture;
  const tasks = capture.tasks.filter((item) => !selected || item.id === selected);
  const height = Math.max(120, 29 * tasks.length + 38);
  const width = Math.max(200, canvas.parentElement.clientWidth);
  const ratio = window.devicePixelRatio || 1;
  canvas.style.height = height + "px";
  canvas.width = Math.round(width * ratio);
  canvas.height = Math.round(height * ratio);
  ctx.scale(ratio, ratio);
  ctx.font = "12px Consolas, monospace";
  ctx.fillStyle = "#a9b7cf";
  if (!tasks.length) {
    ctx.fillText("无完整时间线", 14, 30);
    return;
  }
  const scale = Math.max(1, capture.metadata.end - capture.metadata.start);
  const x = (time) => 64 + (width - 84) * time / scale;
  const cursor = capture.events[view.cursor - 1]?.[1] || 0;
  for (let i = 0; i <= 4; i++) {
    const left = x(scale * i / 4);
    ctx.fillStyle = "#313c50";
    ctx.fillRect(left, 22, 1, height - 27);
    ctx.fillStyle = "#a9b7cf";
    ctx.textAlign = i === 4 ? "right" : "left";
    ctx.fillText(ms(scale * i / 4).toFixed(1), left, 16);
  }
  const lanes = new Map();
  ctx.textAlign = "left";
  tasks.forEach((task, index) => {
    const y = 30 + index * 29;
    lanes.set(task.id, y);
    ctx.fillText("T" + task.id, 12, y + 12);
  });
  for (const [start, end, task, kind] of capture.intervals) {
    if (!lanes.has(task) || start >= cursor || end === start) continue;
    ctx.fillStyle = color[kind] || color.blocked;
    ctx.fillRect(x(start), lanes.get(task), Math.max(.7, x(Math.min(end, cursor)) - x(start)), 16);
  }
  ctx.fillStyle = "#eef2fa";
  ctx.fillRect(x(cursor), 22, 1, height - 27);
}

function budgetText(sample) {
  const { policy, hz } = view.capture.metadata;
  if (policy === "rr") return "RR 按时间片轮转，日志中没有每个任务的剩余预算。";
  if (!sample) return "尚未观测到预算采样。";
  const { id, kind, ticks } = sample;
  let value;
  if (["mlfq", "mlfq-test", "mlfq-accounting-test"].includes(policy)) {
    value = ticks + " 个调度节拍";
  } else if (["mlfq-runtime", "mlfq-runtime-test", "mlfq-runtime-starvation",
    "mlfq-aging", "mlfq-aging-test"].includes(policy) && hz > 0) {
    value = ticks + " 个硬件计时单位（" + number(ms(ticks)) + " ms）";
  } else {
    value = ticks + "（单位未知）";
  }
  return "最近预算采样 · T" + id + " " + kind + " " + value + "。当前剩余预算未知。";
}

function renderSchedule(state, counts) {
  const queues = $("queues");
  queues.replaceChildren();
  facts($("facts-schedule"), [["策略", view.capture.metadata.policy || "未知"], ["观测任务总数", view.capture.tasks.length],
    ["当前运行 / 就绪 / 阻塞", counts.join(" / ")], ["KTRACE", "v" + (view.capture.metadata.v || "—")]]);
  const tasks = [...state.tasks.values()].sort((a, b) => a.id - b.id);
  for (const [label, matches] of [["运行", (task) => task.status === "RUNNING"],
    ...[0, 1, 2].map((q) => ["Q" + q, (task) => task.status === "READY" && task.level === q])]) {
    const row = node("div", undefined, "queue-row");
    const chips = node("div", undefined, "chips");
    for (const task of tasks.filter(matches)) {
      const chip = node("button", "T" + task.id, "chip");
      chip.addEventListener("click", () => { $("task").value = task.id; render(); });
      chips.append(chip);
    }
    if (!chips.children.length) chips.append(node("span", "无观测成员", "note"));
    row.append(node("strong", label), chips);
    queues.append(row);
  }
  const event = view.capture.events[view.cursor - 1];
  $("current-event").textContent = event
    ? "T" + event[3] + " · " + event[4] + " · " + describe(event) : "等待播放或选择事件";
  $("budget").textContent = budgetText(state.budget);
  drawTimeline();
}

function renderLifecycle() {
  const id = Number($("task").value);
  const events = view.capture.events.slice(0, view.cursor).filter((event) => !id || event[3] === id);
  const rows = events.slice(-250).reverse().map((event) => {
    const row = node("tr");
    for (const value of [event[0], ms(event[1]).toFixed(3), "T" + event[3] + " / " + event[2], event[4], describe(event)]) {
      row.append(node("td", value));
    }
    return row;
  });
  if (!rows.length) {
    const row = node("tr");
    const cell = node("td", "当前回放位置没有匹配事件。");
    cell.colSpan = 5;
    row.append(cell);
    rows.push(row);
  }
  $("events").replaceChildren(...rows);
  $("event-count").textContent = "匹配 " + events.length + " 条 · 显示最近 " + Math.min(250, events.length) + " 条";
}

function renderGateway(state) {
  const target = $("pipeline");
  target.replaceChildren();
  if (!view.replay.gateway) {
    target.append(node("p", "请选择 Normal、Burst 或 IPC 试跑记录。", "note"));
    $("workload-progress").textContent = "";
    return;
  }
  const status = (id) => {
    const task = state.tasks.get(id);
    return "T" + id + " · " + (task.status === "BLOCKED" ? task.reason : task.status);
  };
  const ids = (role) => [...state.roles].filter(([, name]) => name === role).map(([id]) => id);
  const diagram = node("div", undefined, "pipeline");
  const pipes = [...state.pipes.entries()];
  ["周期采集", "数据处理", "结果输出"].forEach((role, index) => {
    if (index) {
      const entry = pipes[index - 1];
      const pipe = node("div", undefined, "pipe");
      pipe.append(node("strong", index === 1 ? "→ Pipe A →" : "→ Pipe B →"));
      pipe.append(node("div", entry ? entry[1].freed ? "已释放"
        : entry[1].bytes + " / " + entry[1].capacity + " B" : "未观测", "note"));
      diagram.append(pipe);
    }
    const endpoint = node("div", undefined, "node");
    endpoint.append(node("h3", role), node("div", ids(role).map(status).join(" · ") || "未观测"));
    diagram.append(endpoint);
  });
  const workers = node("div", undefined, "workers");
  for (const role of ["前台查询", "后台计算"]) {
    const tasks = ids(role);
    workers.append(node("span", role + " · " + (tasks.map((id) => status(id)
      + (state.progress.has(id) ? " · " + state.progress.get(id) + " 条" : "")).join(" / ") || "未观测"), "node"));
  }
  target.append(diagram, workers);
  $("workload-progress").textContent = "已生成 " + state.generated + " 条 · 已校验输出 " + state.completed
    + " 条 · 查询完成 " + (ids("前台查询").length ? state.queries + " 次" : "未观测");
}

function renderCharts(charts) {
  $("charts").replaceChildren(...charts.map((chart) => {
    const panel = node("article", undefined, "panel chart");
    panel.append(node("small", chart.group, "note"), node("h2", chart.title), node("p", chart.workload, "note"));
    const max = Math.max(1e-9, ...chart.bars.map((bar) => bar.value));
    for (const bar of chart.bars) {
      const row = node("div", undefined, "bar-row");
      const label = node("div", undefined, "bar-label");
      const value = number(bar.value) + " " + chart.unit + (bar.n === null ? "" : " · n=" + bar.n);
      label.append(node("span", bar.label), node("strong", value));
      const meter = node("meter");
      meter.max = max;
      meter.value = bar.value;
      meter.setAttribute("aria-label", bar.label + " " + value);
      row.append(label, meter);
      panel.append(row);
    }
    panel.append(node("p", chart.limit + " 指标字段 " + chart.metric + "。", "note"), node("p", chart.source, "source"));
    return panel;
  }));
}

function render() {
  const capture = view.capture;
  if (!capture) return;
  $("position").value = view.cursor;
  $("counter").textContent = view.cursor + " / " + capture.events.length + " · "
    + (capture.metadata.hz ? ms(capture.events[view.cursor - 1]?.[1] || 0).toFixed(3) + " ms" : "未知");
  $("source").textContent = view.replay.source + " · " + capture.status
    + (view.replay.sha256 ? " · SHA-256 " + view.replay.sha256 : "")
    + (capture.errors.length ? " · " + capture.errors.join("；") : "");
  for (const key of ["play", "reset", "step", "position"]) $(key).disabled = !capture.events.length;
  if (view.page === "lifecycle") {
    renderLifecycle();
    return;
  }
  if (view.page === "performance") return;
  const state = replayState();
  const tasks = [...state.tasks.values()];
  const counts = ["RUNNING", "READY", "BLOCKED"].map((status) => tasks.filter((task) => task.status === status).length);
  if (view.page === "schedule") renderSchedule(state, counts);
  if (view.page === "overview") renderOverview(counts);
  if (view.page === "gateway") renderGateway(state);
}

async function selectSample() {
  const generation = ++view.generation;
  try {
    const data = await fetchJson("data/" + $("sample").value);
    if (generation === view.generation) loadReplay(data);
  } catch (error) {
    if (generation === view.generation) fail(error);
  }
}

document.querySelectorAll("nav button").forEach((button) => {
  button.addEventListener("click", () => {
    view.page = button.dataset.page;
    $("title").textContent = button.textContent;
    document.querySelectorAll("nav button").forEach((item) => item.removeAttribute("aria-current"));
    button.setAttribute("aria-current", "page");
    document.querySelectorAll("[data-panel]").forEach((panel) => { panel.hidden = panel.dataset.panel !== view.page; });
    $("controls").hidden = view.page === "performance";
    if (view.page === "performance") pause();
    render();
  });
});
$("play").addEventListener("click", () => {
  if (view.playing) return pause();
  if (view.cursor === view.capture.events.length) seek(0);
  view.playing = true;
  $("play").textContent = "暂停";
  view.lastFrame = performance.now();
  view.frame = requestAnimationFrame(tick);
});
$("reset").addEventListener("click", () => { pause(); seek(0); });
$("step").addEventListener("click", () => { pause(); seek(view.cursor + 1); });
$("task").addEventListener("change", render);
$("sample").addEventListener("change", selectSample);
$("capture").addEventListener("change", () => setCapture(Number($("capture").value)));
$("position").addEventListener("input", () => { pause(); seek(Number($("position").value)); });
$("import").addEventListener("change", async () => {
  const file = $("import").files[0];
  if (!file) return;
  const generation = ++view.generation;
  try {
    if (file.size > 20_000_000) throw new Error("回放 JSON 上限为 20 MB。");
    const replay = JSON.parse(await file.text());
    if (generation === view.generation) loadReplay(replay);
  } catch (error) {
    if (generation === view.generation) fail(error);
  } finally {
    $("import").value = "";
  }
});
window.addEventListener("resize", () => { if (view.page === "schedule" && view.capture) drawTimeline(); });

fetchJson("data/samples.json").then((samples) => {
  for (const sample of samples) $("sample").add(new Option(sample.label, sample.file));
  return selectSample();
}).catch(fail);
fetchJson("data/performance.json").then(renderCharts).catch(fail);
