"""Build crates/jlc-gui/ui/index.html from the page template plus Tailwind CSS.

The page is a single static HTML file with vanilla JS: every control is bound to
a Tauri command and every readout to the `get_live` / `get_state` snapshots.

Styles live in two files next to the UI:

    crates/jlc-gui/ui-src/src.css        Tailwind source (tokens, component classes)
    crates/jlc-gui/ui-src/tailwind.css   compiled + minified, only the used classes

This script only *inlines* the compiled file, so rebuilding the page needs no
Node.js at all. Regenerate tailwind.css with `tools/build-css.py` after adding
or changing utility classes.

    python tools/build-ui.py
"""
import io
import os

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
UI = os.path.join(ROOT, "crates", "jlc-gui", "ui")
UI_SRC = os.path.join(ROOT, "crates", "jlc-gui", "ui-src")
TAILWIND_CSS = os.path.join(UI_SRC, "tailwind.css")


def load_css():
    """Compiled Tailwind output, ready to inline into <style>."""
    return io.open(TAILWIND_CSS, encoding="utf-8").read()


# ------------------------------------------------------------------ HTML body
BODY = """<body class="font-sans antialiased select-none">
<div id="page" class="mx-auto w-[1132px] p-4">
  <div class="grid grid-cols-12 gap-3">

    <!-- ===================== CPU ===================== -->
    <section class="card col-span-6 row-span-2 self-start">
      <div class="card-b">
        <div class="grid grid-cols-[150px_1fr] items-center gap-4">
          <div class="flex flex-col items-center self-center">
            <div class="temp"><span id="cpu-temp">--</span><span class="ml-1 text-2xl font-normal text-muted-foreground">°C</span></div>
          </div>
          <div class="grid gap-2">
            <div class="grid grid-cols-3 gap-2">
              <div class="box"><div class="k">Usage</div><div class="mono mt-0.5 text-sm font-medium whitespace-nowrap"><span id="cpu-util">--</span> %</div></div>
              <div class="box"><div class="k">Power</div><div class="mono mt-0.5 text-sm font-medium whitespace-nowrap"><span id="cpu-power">--</span> W</div></div>
              <div class="box"><div class="k">Clock</div><div class="mono mt-0.5 text-sm font-medium whitespace-nowrap"><span id="cpu-clock">--</span> MHz</div></div>
            </div>
            <div class="box">
              <div class="flex items-center justify-between gap-2"><span class="k">RAM</span><span id="ram-speed" class="k mono whitespace-nowrap">--</span></div>
              <div class="mono mt-0.5 text-sm font-medium whitespace-nowrap"><span id="ram-used">--</span> GB</div>
              <div class="mt-1.5 util-wrap" style="background:var(--util-track)"><div id="ram-bar" class="util-fill" style="width:0%;background:var(--primary)"></div></div>
            </div>
          </div>
        </div>
        <div class="divider">
          <div class="grid grid-cols-4 gap-x-4 gap-y-3">
            {NUMS}
          </div>
          <div class="mt-3 grid grid-cols-4 gap-x-4 gap-y-3 items-start">
            {NUM_FREQ}
            {NUM_CORES}
            <div class="cell">
              <div class="cap"></div>
              <div class="ctl-row"><div id="seg-boost" class="seg grid-cols-2 w-full h-7"><div data-v="0">默频</div><div data-v="1" class="on">睿频</div></div></div>
            </div>
            <div class="cell">
              <div class="cap"></div>
              <div class="ctl-row"><div id="seg-power" class="seg grid-cols-3 w-full h-7"><div data-v="0">能效</div><div data-v="1" class="on">平衡</div><div data-v="2">性能</div></div></div>
            </div>
          </div>
        </div>
      </div>
    </section>

    <!-- ===================== GPU ===================== -->
    <section class="card col-span-6">
      <div class="card-b">
        <div class="grid grid-cols-[150px_1fr] items-center gap-4">
          <div class="flex flex-col items-center self-center">
            <div class="temp"><span id="gpu-temp">--</span><span class="ml-1 text-2xl font-normal text-muted-foreground">°C</span></div>
          </div>
          <div class="grid gap-2">
            <div class="grid grid-cols-3 gap-2">
              <div class="box"><div class="k">Usage</div><div class="mono mt-0.5 text-sm font-medium whitespace-nowrap"><span id="gpu-util">--</span> %</div></div>
              <div class="box"><div class="k">Power</div><div class="mono mt-0.5 text-sm font-medium whitespace-nowrap"><span id="gpu-power">--</span> W</div></div>
              <div class="box"><div class="k">Clock</div><div class="mono mt-0.5 text-sm font-medium whitespace-nowrap"><span id="gpu-clock">--</span> MHz</div></div>
            </div>
            <div class="box">
              <div class="flex items-center justify-between gap-2"><span class="k">VRAM</span><span id="vram-clock" class="k mono whitespace-nowrap">--</span></div>
              <div class="mono mt-0.5 text-sm font-medium whitespace-nowrap"><span id="vram-used">--</span> GB</div>
              <div class="mt-1.5 util-wrap" style="background:var(--util-track)"><div id="vram-bar" class="util-fill" style="width:0%;background:var(--primary)"></div></div>
            </div>
          </div>
        </div>
        <div class="divider">
          <div class="grid grid-cols-[1fr_1fr_1.9fr] gap-x-3 gap-y-3 items-start">
            {NUM_GPU_OC}
            {NUM_VRAM_OC}
            {LOCK_BOX}
          </div>
        </div>
      </div>
    </section>

    <!-- ===================== 性能模式（裸按钮组） ===================== -->
    <div class="col-span-6 self-start">
      <div id="seg-mode" class="seg grid grid-cols-3 w-full">
        <div data-v="quiet" class="flex flex-col items-center py-2"><span class="text-xs">安静</span><span class="mono mt-0.5 text-sm text-muted-foreground" data-w="45+30">-- + -- W</span></div>
        <div data-v="balance" class="flex flex-col items-center py-2"><span class="text-xs">均衡</span><span class="mono mt-0.5 text-sm text-muted-foreground" data-w="85+120">-- + -- W</span></div>
        <div data-v="performance" class="flex flex-col items-center py-2"><span class="text-xs">狂飙</span><span class="mono mt-0.5 text-sm text-muted-foreground" data-w="101+140">-- + -- W</span></div>
      </div>
    </div>

    <!-- ===================== 电池养护 ===================== -->
    <section class="card col-span-4" id="battery-card">
      <div class="card-b">
        <div class="grid grid-cols-2 gap-2">
          <div class="box py-2"><div class="k">电源</div><div class="mono mt-0.5 text-xl font-semibold whitespace-nowrap"><span id="bat-ac">--</span></div></div>
          <div class="box py-2"><div class="k">电量</div><div class="mono mt-0.5 text-xl font-semibold"><span id="bat-soc">--</span><span id="bat-soc-sub" class="ml-1 text-[10px] font-normal text-muted-foreground"></span></div></div>
        </div>
        <div class="divider" id="battery-ctl">
          <div class="grid gap-1">
            <div class="lbl flex items-center justify-between"><span id="bat-label">电池养护</span><span id="bat-limit-val" class="val">--</span></div>
            <input id="bat-limit" type="range" min="50" max="100" value="80" class="sld">
            <div class="range"><span>50 %</span><span>100 %</span></div>
          </div>
        </div>
      </div>
    </section>

    <!-- ===================== 风扇 ===================== -->
    <section class="card col-span-4">
      <div class="card-b">
        <div class="grid grid-cols-2 gap-2">
          <div class="box py-2"><div class="k">CPU</div><div class="mono mt-0.5 text-xl font-semibold"><span id="fan-cpu">--</span><span class="ml-1 text-[10px] font-normal text-muted-foreground">RPM</span></div></div>
          <div class="box py-2"><div class="k">GPU</div><div class="mono mt-0.5 text-xl font-semibold"><span id="fan-gpu">--</span><span class="ml-1 text-[10px] font-normal text-muted-foreground">RPM</span></div></div>
        </div>
        <div class="divider">
          <div class="grid gap-1">
            <div class="lbl flex items-center justify-between">转速限制<span id="fan-level-val" class="val">--</span></div>
            <input id="fan-level" type="range" min="35" max="50" value="42" class="sld">
            <div class="range"><span id="fan-lo">35</span><span id="fan-hi">50</span></div>
          </div>
        </div>
      </div>
    </section>

    <!-- ===================== 灯光与设备 ===================== -->
    <section class="card col-span-4">
      <div class="card-b">
        <div class="grid gap-1">
          <div class="lbl flex items-center justify-between"><span class="flex items-center gap-2">键盘背光
            <button class="swatch" id="kb-swatch" style="background:#ffffff" title="选择颜色"></button>
            <input type="color" id="kb-color-input" value="#ffffff" class="sr-only">
          </span></div>
          <input id="kb-bright" type="range" min="0" max="3" value="3" step="1" class="sld">
          <div class="range"><span>关</span><span>1</span><span>2</span><span>3</span></div>
        </div>
        <div class="divider">
          <div class="grid grid-cols-2 gap-2">
            <div class="ctl"><span class="text-xs">触摸板锁</span><span id="sw-tp" class="sw"></span></div>
            <div class="ctl"><span class="text-xs">显卡直连</span><span id="sw-mux" class="sw on"></span></div>
            <div class="ctl"><span class="text-xs">氛围灯</span><span id="sw-ambient" class="sw"></span></div>
            <div class="ctl"><span class="text-xs">Fn 锁</span><span id="sw-fn" class="sw on"></span></div>
          </div>
        </div>
      </div>
    </section>
  </div>
</div>
"""


def cap_num(v, unit):
    """Range caption for one bound: typographic minus, unit only when given."""
    return ('−' if v < 0 else '') + str(abs(v)) + (f' {unit}' if unit else '')


def num(idx, label, unit, lo, hi, step, sw=""):
    """[−][value unit][+] with a range caption; optional small switch in the label row.

    `lo`/`hi` are numbers, not display strings: the same pair feeds the two clamp
    attributes and the caption. Written as strings with a typographic minus
    (e.g. "-50" → "−50"), `parseFloat(data-lo)` reads NaN, the clamp turns NaN,
    and the box renders "+NaN" the first time it is touched.
    """
    unit_html = f'<span class="text-[10px] text-muted-foreground pointer-events-none">{unit}</span>' if unit else ''
    return f"""<div class="cell">
  <div class="cap">{label}{sw}</div>
  <div class="num" data-step="{step}" data-lo="{lo}" data-hi="{hi}">
    <button type="button">−</button>
    <div class="flex items-center justify-center gap-0.5 px-1"><input id="num-{idx}" data-unit="{unit}">{unit_html}</div>
    <button type="button">+</button>
  </div>
  <div class="range"><span>{cap_num(lo, unit)}</span><span>{cap_num(hi, unit)}</span></div>
</div>"""


NUMS = (num("ppt-slow", "长时功耗", "W", 15, 120, 5)
        + num("ppt-fast", "短时功耗", "W", 15, 140, 5)
        + num("tctl", "温度墙", "°C", 60, 100, 1)
        + num("co", "电压调节", "", -50, 0, 1))
NUM_FREQ = num("freq-cap", "CPU 频率上限", "MHz", 2400, 5400, 100, '<span id="sw-cap" class="sw on"></span>')
NUM_CORES = num("cores", "核心停放", "", 0, 16, 1)
NUM_GPU_OC = num("gpu-oc", "GPU 超频", "MHz", 0, 250, 15)
NUM_VRAM_OC = num("vram-oc", "VRAM 超频", "MHz", 0, 1000, 50)
# GPU clock lock: one caption with the switch on its right, one box holding
# both thresholds ("[−] 210 – 2000 [+]"), the range line carries the unit once.
# Both thresholds live in one box. The − / + buttons step the value next to
# them (lower bound on the left, upper bound on the right) and the bounds are
# re-clamped so the lower bound can never exceed the upper one.
LOCK_BOX = """<div class="cell">
  <div class="cap">锁定核心频率<span id="sw-lock" class="sw"></span></div>
  <div class="ctl-row grid grid-cols-2 gap-2">
    <div class="num lock" data-lock-side="lo" data-step="50" data-lo="0" data-hi="3000">
      <button type="button">−</button>
      <div class="flex items-center justify-center gap-0.5 px-0.5"><input id="num-lock-lo" inputmode="numeric" value="0"><span class="unit">MHz</span></div>
      <button type="button">+</button>
    </div>
    <div class="num lock" data-lock-side="hi" data-step="50" data-lo="0" data-hi="3000">
      <button type="button">−</button>
      <div class="flex items-center justify-center gap-0.5 px-0.5"><input id="num-lock-hi" inputmode="numeric" value="2000"><span class="unit">MHz</span></div>
      <button type="button">+</button>
    </div>
  </div>
  <div class="range"><span>0 MHz</span><span>3000 MHz</span></div>
</div>"""


SCRIPT = r"""<script>
const invoke = window.__TAURI__?.core?.invoke;
const $ = (id) => document.getElementById(id);
const $$ = (sel) => Array.from(document.querySelectorAll(sel));

let state = null;        // StateSnapshot (forms, capabilities) — refreshed on load/after actions
let live = null;         // LiveSnapshot (metrics) — polled every second

// ---------------------------------------------------------------- utils
// The UI has no notification surface: command results go to the console so a
// failure is diagnosable without a popup covering the readouts.
function note(msg, isErr) {
  (isErr ? console.error : console.info)('[jiaolong]', String(msg ?? ''));
}

function setText(id, v) {
  const el = $(id);
  if (el && el.textContent !== v) el.textContent = v;
}

function setBar(id, pct) {
  const el = $(id);
  if (!el) return;
  const p = Math.max(0, Math.min(100, Number(pct) || 0));
  const w = p.toFixed(1) + '%';
  if (el.style.width !== w) el.style.width = w;
}

function setSw(id, on) {
  const el = $(id);
  if (el) el.classList.toggle('on', !!on);
}

/** Writes a value into a form control unless the user is interacting with it. */
function setValue(id, value) {
  const el = $(id);
  if (!el) return;
  if (document.activeElement === el) return;
  const next = String(value);
  if (el.value !== next) el.value = next;
}

function setSeg(sel, value) {
  $$(sel + ' > div').forEach((d) => d.classList.toggle('on', d.dataset.v === String(value)));
}

const fmt1 = (v) => (v == null || !isFinite(v)) ? '--' : (Math.round(v * 10) / 10).toFixed(1);
const fmt0 = (v) => (v == null || !isFinite(v)) ? '--' : String(Math.round(v));

// ---------------------------------------------------------------- command wrapper
const SETTLE = { set_mode: [500, 1500, 3000, 5000], smu_apply: [300, 900, 1500], set_fan_level: [300, 1200], windows_power: [200, 700], gpu_oc: [300, 800], gpu_lock: [300, 800] };

async function call(cmd, args, opts) {
  opts = opts || {};
  if (!invoke) { note('未检测到 Tauri 运行时（请用 jlc-gui.exe 启动）', true); return null; }
  try {
    const result = await invoke(cmd, args || {});
    if (!opts.quiet) note(result);
    await refreshLive();
    (SETTLE[cmd] || []).forEach((ms) => setTimeout(refreshLive, ms));
    if (!opts.noState) {
      // The forms follow the firmware read-back, so they are refreshed after a
      // short settle rather than immediately (BIOS applies limits asynchronously).
      const last = (SETTLE[cmd] || [0]).slice(-1)[0];
      setTimeout(refreshState, Math.max(250, last));
    }
    return result;
  } catch (e) {
    note(String(e), true);
    return null;
  }
}

// ---------------------------------------------------------------- window fit
// The page measures itself after every layout change and asks the shell to
// size the window to exactly that, so there is no scrollbar and no dead space.
let fitTimer = null;
function fitWindow() {
  if (!invoke) return;
  clearTimeout(fitTimer);
  fitTimer = setTimeout(() => {
    // Measure the content wrapper (not the viewport-sized <html>): its
    // bounding box is exactly what the window must fit.
    const box = document.getElementById('page');
    if (!box) return;
    const r = box.getBoundingClientRect();
    invoke('fit_window', { width: Math.ceil(r.width), height: Math.ceil(r.height) }).catch(() => {});
  }, 60);
}
window.addEventListener('resize', fitWindow);
window.addEventListener('load', fitWindow);

// ---------------------------------------------------------------- live rendering
// BIOS encoding of the performance mode register (WMI SystemPerMode).
const MODE_KEY = { 0: 'balance', 1: 'performance', 2: 'quiet' };
const AC_LABEL = { 1: '接通（Type-C）', 2: '接通（圆口）', 0: '接通' };

function renderLive(l) {
  if (l.paused) return;   // parked in the tray: no samples were taken
  live = l;
  // CPU
  setText('cpu-temp', fmt0(l.cpu_temperature_c));
  setText('cpu-util', fmt0(l.cpu_utilization));
  setText('cpu-power', fmt1(l.cpu_power_w));
  setText('cpu-clock', fmt0(l.cpu_frequency_mhz));
  if (l.memory) {
    const m = l.memory;
    const used = m.used_mib / 1024, total = (m.total_visible_mib || m.total_gib * 1024) / 1024;
    setText('ram-used', `${fmt1(used)} / ${fmt0(total)}`);
    const mts = m.modules && m.modules[0] ? m.modules[0].configured_mts : null;
    setText('ram-speed', (mts ? mts + ' MT/s' : '') + (m.timing_summary ? ' · ' + m.timing_summary : ''));
    setBar('ram-bar', total > 0 ? used / total * 100 : 0);
  }
  // GPU
  if (l.gpu) {
    const g = l.gpu;
    setText('gpu-temp', fmt0(g.temperature_c));
    setText('gpu-util', fmt0(g.utilization_percent));
    setText('gpu-power', fmt1(g.power_watts));
    setText('gpu-clock', fmt0(g.core_clock_mhz));
    setText('vram-clock', fmt0(g.memory_clock_mhz) + ' MHz');
    const vu = (g.memory_used_mib || 0) / 1024, vt = (g.memory_total_mib || 0) / 1024;
    setText('vram-used', `${fmt1(vu)} / ${fmt0(vt)}`);
    setBar('vram-bar', vt > 0 ? vu / vt * 100 : 0);
  }
  // Fans
  setText('fan-cpu', fmt0(l.cpu_fan_rpm));
  setText('fan-gpu', fmt0(l.gpu_fan_rpm));
  if (l.fan_level_min != null) setText('fan-lo', l.fan_level_min);
  if (l.fan_level_max != null) setText('fan-hi', l.fan_level_max);
  if (l.fan_level_min != null && l.fan_level_max != null) {
    const el = $('fan-level'); el.min = l.fan_level_min; el.max = l.fan_level_max;
  }
  // Show the stored level clamped to the active window: the register may
  // still hold the previous mode's value until the firmware (or switch_mode)
  // rewrites it.
  if (l.bios_fan_level != null) {
    const lo2 = Number(l.fan_level_min ?? 0), hi2 = Number(l.fan_level_max ?? 255);
    const shown = Math.min(hi2, Math.max(lo2, l.bios_fan_level));
    setValue('fan-level', shown); setText('fan-level-val', shown);
  }
  // Performance mode highlight. The W figures are the firmware's design values
  // for each mode (CPU long-term + GPU TGP), not the live draw.
  if (l.performance_mode != null) setSeg('#seg-mode', MODE_KEY[l.performance_mode]);
  $$('#seg-mode [data-w]').forEach((el) => { el.textContent = el.dataset.w.replace('+', ' + ') + ' W'; });
  // Battery
  renderBattery(l.battery, l.ac_type);
}

function renderBattery(b, acType) {
  if (!b) return;
  const present = !!b.battery_present;
  const acText = b.ac_online ? (AC_LABEL[acType] ?? AC_LABEL[0]) : '未接';
  setText('bat-ac', acText);
  setText('bat-soc', present ? fmt0(b.soc_percent) : '无电池');
  setText('bat-soc-sub', present ? (b.charging ? '% 充电中' : '%') : '');
  const ctl = $('battery-ctl');
  if (!present) {
    // No battery: the control column is greyed and inert. The readouts
    // ("无电池") already say why, so there is no extra caption.
    ctl.classList.add('dim');
    setText('bat-limit-val', '不可用');
    return;
  }
  ctl.classList.remove('dim');
  const lim = b.charge_limit_percent;
  setText('bat-label', lim != null ? '电池养护 · 已启用' : '电池养护');
  setText('bat-limit-val', lim != null ? lim + ' %' : '未启用');
  if (lim != null) setValue('bat-limit', lim);
}

async function refreshLive() {
  if (!invoke) return;
  try {
    renderLive(await invoke('get_live'));
  } catch (e) {
    note('实时刷新失败: ' + e, true);
  }
}

// ---------------------------------------------------------------- state rendering (forms)
// Everything here is a *reading*: firmware/OS read-back where the interface
// offers one, "—" where it does not. The app keeps no settings of its own, so a
// freshly opened window reports unknown instead of a value from an earlier run.
const UNKNOWN = '\u2014';

// Built-in starting values for the two switch-gated settings. They live in the
// page, not in a file: a switch already says whether the value is in force, so
// the box only has to hold something sensible for the moment it is flipped on.
const DEFAULT_FREQ_CAP_MHZ = 5000;
const DEFAULT_LOCK_MIN_MHZ = 0;
const DEFAULT_LOCK_MAX_MHZ = 2000;

/** Writes a box: a number through `format`, otherwise the "unknown" mark. */
function setBox(id, value, format) {
  if (value == null || !Number.isFinite(Number(value))) { setValue(id, UNKNOWN); return; }
  setValue(id, format ? format(Number(value)) : String(value));
}

// CPU power limits come from the SMU firmware read-back (PM table): the BIOS
// re-applies them on every mode switch, so only the firmware knows the truth.
function renderState(s) {
  state = s;
  const rb = s.live_readback || {};
  const lim = s.smu_limits || {};
  setBox('num-ppt-slow', lim.stapm_limit_w, Math.round);
  setBox('num-ppt-fast', lim.fast_limit_w, Math.round);
  // Tctl limit, Curve Optimizer, GPU offsets and the GPU clock lock have no
  // read-back command at all: they show what this session wrote, or "—".
  setBox('num-tctl', s.tctl_limit);
  // Rendered through fmtNum so the box looks the same before and after a step
  // ("−20", not "-20" turning into "−25" on the first click).
  setBox('num-co', s.co_value, (v) => fmtNum($('num-co'), v));
  // CPU frequency cap: the switch carries the state (on = a cap is enforced),
  // the box always holds a usable ceiling so turning the switch on applies a
  // real number. When no cap is active the box falls back to the built-in
  // 5000 MHz; nothing is remembered from an earlier run.
  const freqCap = rb.cpu_freq_max_mhz;
  setSw('sw-cap', freqCap > 0);
  setBox('num-freq-cap', freqCap > 0 ? freqCap : DEFAULT_FREQ_CAP_MHZ);
  // Core parking: the read-back reports the physical core count when no parking
  // pin is configured, which is the same state as "0" (nothing limited).
  const parked = rb.active_cores;
  setBox('num-cores', (parked == null || (rb.physical_cores && parked >= rb.physical_cores)) ? 0 : parked);
  setSeg('#seg-boost', rb.boost_mode !== 0 ? 1 : 0);
  const pm = rb.power_mode;
  $$('#seg-power > div').forEach((d) => d.classList.toggle('on',
    (pm === '最佳能效' && d.dataset.v === '0') || (pm === '平衡' && d.dataset.v === '1') || (pm === '最佳性能' && d.dataset.v === '2')));
  setBox('num-gpu-oc', s.gpu_core_offset_mhz, (v) => fmtNum($('num-gpu-oc'), v));
  setBox('num-vram-oc', s.gpu_mem_offset_mhz, (v) => fmtNum($('num-vram-oc'), v));
  // GPU clock lock: the firmware cannot report the applied range, so the
  // switch carries the state (on = a lock was applied by this session) and the
  // boxes hold the built-in 0 / 2000 MHz when nothing is applied.
  const lock = s.gpu_clock_lock || null;
  setSw('sw-lock', !!lock);
  setBox('num-lock-lo', lock ? lock.min_mhz : DEFAULT_LOCK_MIN_MHZ);
  setBox('num-lock-hi', lock ? lock.max_mhz : DEFAULT_LOCK_MAX_MHZ);
  if (s.wmi) {
    const w = s.wmi;
    setValue('kb-bright', w.rgb_brightness);
    const hex = (n) => n.toString(16).padStart(2, '0').toUpperCase();
    const col = '#' + hex(w.rgb_color[0]) + hex(w.rgb_color[1]) + hex(w.rgb_color[2]);
    $('kb-swatch').style.background = col;
    $('kb-color-input').value = col;
    setSw('sw-tp', w.touchpad_lock === 1);
    setSw('sw-mux', w.gpu_mode === 1);
    setSw('sw-ambient', w.ambient_light === 1);
    setSw('sw-fn', w.fn_lock === 1);
  }
  fitWindow();
}

async function refreshState() {
  if (!invoke) return;
  try { renderState(await invoke('get_state')); } catch (e) { note('状态刷新失败: ' + e, true); }
}

// ---------------------------------------------------------------- numeric steppers
// Boxes display a typographic minus ("−20"), so it is folded back into ASCII
// before parsing: stripping it as if it were junk would read "−20" as +20. The
// em dash is *not* folded — it is the "cannot be read" mark, never a sign.
function parseNum(el) {
  const v = parseFloat(String(el.value).replace(/[\u2212\u2013]/g, '-').replace(/[^\-0-9.]/g, ''));
  return Number.isFinite(v) ? v : 0;
}
/** Clamp bound from a data-* attribute, tolerant of a missing/unparsable one. */
function bound(box, key, fallback) {
  const v = parseFloat(box.dataset[key]);
  return Number.isFinite(v) ? v : fallback;
}
/** True when a box is showing the "cannot be read" mark (or nothing at all). */
function isUnknown(el) {
  return !el || el.value === UNKNOWN || String(el.value).trim() === '';
}
function fmtNum(el, v) {
  const box = el.closest('.num');
  v = Math.max(bound(box, 'lo', -Infinity), Math.min(bound(box, 'hi', Infinity), v));
  if (!Number.isFinite(v)) v = 0;
  if (el.id === 'num-co') return (v === 0 ? '0' : (v < 0 ? '−' + Math.abs(v) : '+' + v));
  if (el.closest('.num.lock')) return String(v);   // unit lives in a sibling span
  if (el.id === 'num-gpu-oc' || el.id === 'num-vram-oc') return '+' + v;
  return String(v);
}

$$('.num').forEach((box) => {
  const step = parseInt(box.dataset.step || '1', 10);
  const inputs = Array.from(box.querySelectorAll('input'));
  box.querySelectorAll('button').forEach((btn) => {
    const inp = inputs[0];
    if (!inp) return;
    btn.addEventListener('click', () => {
      // "—" means the hardware cannot report this setting. Stepping it would
      // have to invent a starting point and then write that invention to the
      // firmware, so the buttons stay inert until a real number is typed.
      if (isUnknown(inp)) { note('该值无法读取，请直接输入新值', true); return; }
      const delta = btn.textContent.trim() === '−' ? -step : step;
      if (box.classList.contains('lock')) {
        // One bound per box: step it, then re-clamp the pair so the lower bound
        // can never overtake the upper one.
        const side = box.dataset.lockSide;
        const lo = side === 'lo' ? parseNum($('num-lock-lo')) + delta : parseNum($('num-lock-lo'));
        const hi = side === 'hi' ? parseNum($('num-lock-hi')) + delta : parseNum($('num-lock-hi'));
        setLockRange(lo, hi);
        lockApply();
        return;
      }
      inp.value = fmtNum(inp, parseNum(inp) + delta);
      inp.dispatchEvent(new Event('change'));
    });
  });
  inputs.forEach((inp) => {
    // "—" is a stand-in for a value that does not exist: select it on focus so
    // typing replaces the mark instead of appending to it.
    inp.addEventListener('focus', () => { if (isUnknown(inp)) inp.select(); });
    // Editing is local until the box is committed: a value reaches the hardware
    // on blur, on Enter, or from the − / + buttons — never per keystroke.
    // Enter is turned into a blur so both paths run exactly one commit.
    inp.addEventListener('keydown', (e) => {
      if (e.key !== 'Enter') return;
      e.preventDefault();
      inp.blur();
    });
    inp.addEventListener('change', () => {
      if (isUnknown(inp)) return;        // still unknown: nothing to normalise
      inp.value = fmtNum(inp, parseNum(inp));
    });
  });
});

// GPU clock lock bounds. The pair is kept ordered at all times: pushing the
// lower bound past the upper one drags the upper bound along (and vice versa),
// so an invalid range can never be sent to the driver.
const LOCK_MIN = 0, LOCK_MAX = 3000;
function clampLock(v) { return Math.max(LOCK_MIN, Math.min(LOCK_MAX, Math.round(Number(v) || 0))); }
function setLockRange(lo, hi) {
  let l = clampLock(lo), h = clampLock(hi);
  if (l > h) {
    // Whichever value moved decides which side gives way.
    if (l !== clampLock(parseNum($('num-lock-lo')))) h = l;
    else l = h;
  }
  setValue('num-lock-lo', l);
  setValue('num-lock-hi', h);
  return { lo: l, hi: h };
}

// ---------------------------------------------------------------- actions
$$('#seg-mode > div').forEach((d) => d.addEventListener('click', () => call('set_mode', { mode: d.dataset.v })));
$$('#seg-power > div').forEach((d) => d.addEventListener('click', () => call('windows_power', { kind: 'mode', value: Number(d.dataset.v) })));
$$('#seg-boost > div').forEach((d) => d.addEventListener('click', () => call('windows_power', { kind: 'boost', value: Number(d.dataset.v) })));

function smu(kind, id) {
  $(id).addEventListener('change', () => call('smu_apply', { kind, value: Math.round(parseNum($(id))) }));
}
smu('slow', 'num-ppt-slow'); smu('fast', 'num-ppt-fast'); smu('tctl', 'num-tctl'); smu('co', 'num-co');

// CPU frequency cap: the switch enables/disables the cap; the number sets the
// ceiling. Switching off lifts the cap (value 0 = no Procx limit).
$('sw-cap').addEventListener('click', () => {
  const on = !$('sw-cap').classList.contains('on');
  call('windows_power', { kind: 'freq', value: on ? Math.round(parseNum($('num-freq-cap'))) : 0 });
});
// Editing the value while the cap is off only stages it; the switch applies it.
$('num-freq-cap').addEventListener('change', () => {
  if (!$('sw-cap').classList.contains('on')) return;
  call('windows_power', { kind: 'freq', value: Math.round(parseNum($('num-freq-cap'))) });
});
$('num-cores').addEventListener('change', () => call('windows_power', { kind: 'cores', value: Math.round(parseNum($('num-cores'))) }));

$('fan-level').addEventListener('input', () => setText('fan-level-val', $('fan-level').value));
$('fan-level').addEventListener('change', () => call('set_fan_level', { level: Number($('fan-level').value) }));

function gpuOc() {
  // NVML writes the core and memory offsets in one call, so both boxes must
  // hold a real number; "—" means neither value is known and nothing is sent.
  if (isUnknown($('num-gpu-oc')) || isUnknown($('num-vram-oc'))) {
    note('GPU 超频的当前值无法读取，请分别填入核心/显存偏移', true);
    return;
  }
  call('gpu_oc', { core: Math.round(parseNum($('num-gpu-oc'))), mem: Math.round(parseNum($('num-vram-oc'))) });
}
$('num-gpu-oc').addEventListener('change', gpuOc);
$('num-vram-oc').addEventListener('change', gpuOc);

// GPU lock: one box with two bounds + one switch that applies the range.
function lockValues() {
  return setLockRange(parseNum($('num-lock-lo')), parseNum($('num-lock-hi')));
}
$('sw-lock').addEventListener('click', () => {
  const on = !$('sw-lock').classList.contains('on');
  if (on) {
    const v = lockValues();
    call('gpu_lock', { min: v.lo, max: v.hi });
  } else call('gpu_unlock');
});
function lockApply() {
  // Only the switch applies; editing while off just stages the range.
  if (!$('sw-lock').classList.contains('on')) return;
  const v = lockValues();
  call('gpu_lock', { min: v.lo, max: v.hi }, { quiet: true });
}
$('num-lock-lo').addEventListener('change', lockApply);
$('num-lock-hi').addEventListener('change', lockApply);

$('bat-limit').addEventListener('input', () => setText('bat-limit-val', $('bat-limit').value + ' %'));
$('bat-limit').addEventListener('change', () => call('battery_set_limit', { percent: Number($('bat-limit').value) }));

// Keyboard backlight
// Keyboard backlight brightness: the slider only previews while dragging, the
// write happens when it is released (same rule as the fan/battery sliders).
$('kb-bright').addEventListener('change', () => call('rgb_set', { brightness: Number($('kb-bright').value) }, { quiet: true, noState: true }));
// The swatch is a proxy for the native colour input: clicking it opens the
// system picker directly (no intermediate palette).
const kbSwatch = $('kb-swatch'), kbColor = $('kb-color-input');
kbSwatch.addEventListener('click', () => kbColor.click());
kbColor.addEventListener('input', () => { kbSwatch.style.background = kbColor.value; });
kbColor.addEventListener('change', () => {
  const col = kbColor.value.replace('#', '').toUpperCase();
  kbSwatch.style.background = '#' + col;
  call('rgb_set', { color: col }, { quiet: true });
});

function bindSwitch(id, kind) {
  $(id).addEventListener('click', () => call('misc_set', { kind, on: !$(id).classList.contains('on') }));
}
bindSwitch('sw-tp', 'tp'); bindSwitch('sw-mux', 'mux'); bindSwitch('sw-ambient', 'ambient'); bindSwitch('sw-fn', 'fn');

// ---------------------------------------------------------------- boot
// While the window sits in the tray the page is hidden, so polling pauses: no
// IPC traffic and no hardware reads until it is brought back.
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible') { refreshLive(); refreshState(); fitWindow(); }
});

(async () => {
  if (!invoke) { note('未检测到 Tauri 运行时（请用 jlc-gui.exe 启动）', true); return; }
  await refreshState();
  await refreshLive();
  fitWindow();
  setInterval(() => { if (document.visibilityState === 'visible') refreshLive(); }, 1000);
})();
</script>
</body>
</html>
"""


# Placeholders are substituted after the fact (BODY is a plain string so the
# CSS/JS braces inside it need no escaping).
BODY = (BODY.replace("{NUMS}", NUMS).replace("{NUM_FREQ}", NUM_FREQ).replace("{NUM_CORES}", NUM_CORES)
        .replace("{NUM_GPU_OC}", NUM_GPU_OC).replace("{NUM_VRAM_OC}", NUM_VRAM_OC)
        .replace("{LOCK_BOX}", LOCK_BOX)
)
assert "{NUM" not in BODY, "unreplaced placeholder in BODY"


css = load_css()
head_html = """<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<meta name="color-scheme" content="light dark" />
<title>蛟龙控制中心</title>
<style>""" + css + """</style>
</head>
"""
html = head_html + BODY + SCRIPT
os.makedirs(UI, exist_ok=True)
io.open(os.path.join(UI, "index.html"), "w", encoding="utf-8", newline="").write(html)
print("wrote index.html", len(html), "bytes; css", len(css))
