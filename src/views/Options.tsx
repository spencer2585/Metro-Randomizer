import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, ControlsInfo, DeviceRef, errText, GameEntry, Input, PadReport, PadState, Settings } from "../api";

// ---------- how inputs read ----------

const KEY_NAMES: Record<string, string> = {
  ArrowUp: "↑", ArrowDown: "↓", ArrowLeft: "←", ArrowRight: "→", Enter: "Enter", Backspace: "Backspace",
  Space: "Space", Escape: "Esc", Tab: "Tab", ShiftLeft: "L Shift", ShiftRight: "R Shift",
  ControlLeft: "L Ctrl", ControlRight: "R Ctrl", AltLeft: "L Alt", AltRight: "R Alt",
};
const PAD_NAMES: Record<string, string> = {
  South: "Bottom face", East: "Right face", West: "Left face", North: "Top face",
  LeftTrigger: "LB / L", RightTrigger: "RB / R", LeftTrigger2: "LT / ZL", RightTrigger2: "RT / ZR",
  Select: "Select / Back", Start: "Start", Mode: "Home / Guide", LeftThumb: "Left stick click", RightThumb: "Right stick click",
  DPadUp: "D-pad ↑", DPadDown: "D-pad ↓", DPadLeft: "D-pad ←", DPadRight: "D-pad →",
};
const AXIS_NAMES: Record<string, string> = {
  LeftStickX: "Left stick", LeftStickY: "Left stick", RightStickX: "Right stick", RightStickY: "Right stick",
  LeftZ: "Left trigger", RightZ: "Right trigger",
};
const HOTKEY_NAMES: Record<string, string> = {
  fast_forward: "Fast forward (hold)",
  fast_forward_toggle: "Fast forward (toggle)",
  switch_game: "Switch game",
  map: "Map (door runs)",
  debug: "Debug panel",
  back: "Back to the app",
};
const BUTTON_NAMES: Record<string, string> = { UP: "Up", DOWN: "Down", LEFT: "Left", RIGHT: "Right", START: "Start", SELECT: "Select" };

function inputName(i: Input): string {
  if ("key" in i) return KEY_NAMES[i.key] ?? i.key.replace(/^Key|^Digit/, "");
  if ("pad" in i) return PAD_NAMES[i.pad] ?? i.pad;
  const arrow = i.axis.endsWith("Y") ? (i.dir > 0 ? "↑" : "↓") : i.axis.endsWith("X") ? (i.dir > 0 ? "→" : "←") : "";
  return `${AXIS_NAMES[i.axis] ?? i.axis} ${arrow}`.trim();
}
const isKey = (i: Input) => "key" in i;
const same = (a: Input, b: Input) => JSON.stringify(a) === JSON.stringify(b);

/** What a controller is pressing, as inputs (buttons + sticks past halfway). */
function padInputs(p: PadState): Input[] {
  const out: Input[] = p.buttons.map((b) => ({ pad: b }));
  for (const [axis, v] of p.axes) if (Math.abs(v) > 0.6) out.push({ axis, dir: v > 0 ? 1 : -1 });
  return out;
}

// ---------- capture ----------

type Capture =
  | { kind: "button"; console: string; game: string | null; button: string; device: "key" | "pad" }
  | { kind: "hotkey"; action: string; device: "key" | "pad" };

export default function Options() {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [info, setInfo] = useState<ControlsInfo | null>(null);
  const [games, setGames] = useState<GameEntry[]>([]);
  const [pads, setPads] = useState<PadState[]>([]);
  const [consoleSel, setConsoleSel] = useState("GBA");
  const [gameSel, setGameSel] = useState<string>(""); // "" = the console's profile
  const [capture, setCapture] = useState<Capture | null>(null);
  const [error, setError] = useState("");
  const [padError, setPadError] = useState<string | null>(null);
  const [report, setReport] = useState<PadReport | null>(null);
  const [showReport, setShowReport] = useState(false);
  const captureRef = useRef<Capture | null>(null);
  captureRef.current = capture;

  useEffect(() => {
    Promise.all([api.settingsGet(), api.controlsInfo(), api.libraryList()]).then(([s, i, g]) => {
      setSettings(s);
      setInfo(i);
      setGames(g);
    }, (e) => setError(errText(e)));
    api.inputError().then(setPadError, () => {});
  }, []);

  // Controllers live (also used to capture controller inputs).
  const padsRef = useRef<PadState[]>([]);
  useEffect(() => {
    const t = setInterval(async () => {
      const p = await api.inputDevices();
      padsRef.current = p;
      setPads(p);
    }, 50);
    return () => clearInterval(t);
  }, []);
  // What SDL sees (controller details), and errors, every half second.
  useEffect(() => {
    const t = setInterval(() => {
      api.inputReport().then(setReport, () => {});
      api.inputError().then(setPadError, () => {});
    }, 500);
    return () => clearInterval(t);
  }, []);

  const save = useCallback(async (next: Settings) => {
    setSettings(next);
    try {
      setSettings(await api.settingsSet(next));
    } catch (e) {
      setError(errText(e));
    }
  }, []);

  // ---- applying a captured input ----
  const apply = useCallback(
    (c: Capture, inputs: Input[]) => {
      if (!settings) return;
      const next: Settings = structuredClone(settings);
      if (c.kind === "button") {
        const prof = c.game ? (next.controls.games[c.game] ??= {}) : next.controls.consoles[c.console];
        const current = prof[c.button] ?? (c.game ? next.controls.consoles[c.console][c.button] ?? [] : []);
        // Replace the inputs of this device type, keep the other's.
        prof[c.button] = [...current.filter((i) => (c.device === "key" ? !isKey(i) : isKey(i))), ...inputs];
      } else {
        const combos = (next.hotkeys[c.action] ?? []).filter((combo) => (c.device === "key" ? !combo.every(isKey) : combo.every(isKey)));
        next.hotkeys[c.action] = [...combos, inputs];
      }
      save(next);
    },
    [settings, save],
  );

  // Keyboard capture: the next key (Escape cancels a controller capture, binds Esc otherwise).
  useEffect(() => {
    if (!capture || capture.device !== "key") return;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      apply(capture, [{ key: e.code }]);
      setCapture(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [capture, apply]);

  // Controller capture: buttons -> the first new input; hotkeys -> everything held
  // together, finished when it's all let go.
  useEffect(() => {
    if (!capture || capture.device !== "pad") return;
    const baseline = new Set(padsRef.current.flatMap(padInputs).map((i) => JSON.stringify(i)));
    let combo: Input[] = [];
    const onEsc = (e: KeyboardEvent) => e.code === "Escape" && setCapture(null);
    window.addEventListener("keydown", onEsc);
    const t = setInterval(() => {
      const now = padsRef.current.flatMap(padInputs);
      const fresh = now.filter((i) => !baseline.has(JSON.stringify(i)));
      // Inputs that were held when capture started count once released.
      for (const k of [...baseline]) if (!now.some((i) => JSON.stringify(i) === k)) baseline.delete(k);
      if (capture.kind === "button") {
        if (fresh.length) {
          apply(capture, [fresh[0]]);
          setCapture(null);
        }
      } else {
        for (const i of fresh) if (!combo.some((c) => same(c, i))) combo = [...combo, i].slice(0, 3);
        if (combo.length && !now.length) {
          apply(capture, combo);
          setCapture(null);
        }
      }
    }, 30);
    return () => {
      clearInterval(t);
      window.removeEventListener("keydown", onEsc);
    };
  }, [capture, apply]);

  const consoleGames = useMemo(() => games.filter((g) => g.platform === consoleSel), [games, consoleSel]);
  if (error) return <div className="page"><div className="banner error">{error}</div></div>;
  if (!settings || !info) return <div className="page dim">Loading…</div>;

  const buttons = info.consoles.find(([c]) => c === consoleSel)?.[1] ?? [];
  const consoleProf = settings.controls.consoles[consoleSel] ?? {};
  const gameProf = gameSel ? settings.controls.games[gameSel] ?? {} : null;

  const setPref = (scope: "consoles" | "games", key: string, uuid: string) => {
    const next: Settings = structuredClone(settings);
    const map = next.controllers[scope];
    if (!uuid) delete map[key];
    else {
      const p = pads.find((x) => x.uuid === uuid) ?? Object.values(map).find((d) => d.uuid === uuid);
      if (p) map[key] = { name: p.name, uuid: p.uuid };
    }
    save(next);
  };
  const deviceOptions = (current?: DeviceRef) => {
    const seen = new Map<string, string>();
    for (const p of pads) seen.set(p.uuid, p.name);
    if (current && !seen.has(current.uuid)) seen.set(current.uuid, `${current.name} (not connected)`);
    return [...seen.entries()];
  };

  const binding = (inputs: Input[] | undefined, device: "key" | "pad") =>
    (inputs ?? []).filter((i) => (device === "key" ? isKey(i) : !isKey(i))).map(inputName).join(", ") || "—";

  const capturing = (c: Capture) => capture && JSON.stringify(capture) === JSON.stringify(c);

  return (
    <div className="page options">
      <div className="page-head">
        <h2>Options</h2>
      </div>

      {/* ---------------- controls ---------------- */}
      <section className="opt-section">
        <h3>Controls</h3>
        <div className="opt-bar">
          <div className="seg">
            {info.consoles.map(([c]) => (
              <button key={c} className={c === consoleSel ? "on" : ""} onClick={() => { setConsoleSel(c); setGameSel(""); }}>
                {c}
              </button>
            ))}
          </div>
          <select value={gameSel} onChange={(e) => setGameSel(e.target.value)}>
            <option value="">All {consoleSel} games</option>
            {consoleGames.map((g) => (
              <option key={g.id} value={g.id}>
                {g.name}
                {settings.controls.games[g.id] && Object.keys(settings.controls.games[g.id]).length ? " (customized)" : ""}
              </option>
            ))}
          </select>
          <div className="spacer" />
          <button
            className="ghost"
            onClick={async () => {
              const d = await api.settingsDefaults();
              const next: Settings = structuredClone(settings);
              if (gameSel) delete next.controls.games[gameSel];
              else next.controls.consoles[consoleSel] = d.controls.consoles[consoleSel];
              save(next);
            }}
          >
            {gameSel ? "Use the console's controls" : "Reset to defaults"}
          </button>
        </div>
        {gameSel && <p className="dim">Buttons you change here apply to this game only; the rest follow the {consoleSel} controls (shown dimmed).</p>}
        <div className="bind-table">
          <div className="bind-row head">
            <span>Button</span>
            <span>Keyboard</span>
            <span>Controller</span>
            <span />
          </div>
          {buttons.map((b) => {
            const own = gameProf ? gameProf[b] : consoleProf[b];
            const shown = own ?? consoleProf[b];
            const inherited = !!gameProf && !own;
            return (
              <div className="bind-row" key={b}>
                <span>{BUTTON_NAMES[b] ?? b}</span>
                {(["key", "pad"] as const).map((device) => {
                  const c: Capture = { kind: "button", console: consoleSel, game: gameSel || null, button: b, device };
                  return (
                    <button key={device} className={"bind" + (inherited ? " inherited" : "") + (capturing(c) ? " capturing" : "")} onClick={() => setCapture(c)}>
                      {capturing(c) ? (device === "key" ? "Press a key…" : "Press a button… (Esc cancels)") : binding(shown, device)}
                    </button>
                  );
                })}
                <span className="row-actions">
                  {gameProf && own && (
                    <button
                      className="link"
                      title="Use the console's binding"
                      onClick={() => {
                        const next: Settings = structuredClone(settings);
                        delete next.controls.games[gameSel][b];
                        save(next);
                      }}
                    >
                      reset
                    </button>
                  )}
                  {!gameProf && (
                    <button
                      className="link"
                      title="Remove all bindings"
                      onClick={() => {
                        const next: Settings = structuredClone(settings);
                        next.controls.consoles[consoleSel][b] = [];
                        save(next);
                      }}
                    >
                      clear
                    </button>
                  )}
                </span>
              </div>
            );
          })}
        </div>
      </section>

      {/* ---------------- controllers ---------------- */}
      <section className="opt-section">
        <h3>Controllers</h3>
        {padError ? (
          <div className="banner error">Controllers can't be read: {padError}</div>
        ) : pads.length === 0 ? (
          <p className="dim">No controllers connected. Plug one in and it shows up here.</p>
        ) : (
          <div className="pad-list">
            {pads.map((p) => (
              <div className="pad" key={`${p.index}-${p.uuid}`}>
                <div className="pad-name">{p.name}</div>
                <div className="pad-live">{padInputs(p).map(inputName).join(" · ") || <span className="dim">press something to test</span>}</div>
              </div>
            ))}
          </div>
        )}
        <div className="opt-grid">
          {info.consoles.map(([c]) => (
            <div className="opt-row" key={c}>
              <label>{c} uses</label>
              <select value={settings.controllers.consoles[c]?.uuid ?? ""} onChange={(e) => setPref("consoles", c, e.target.value)}>
                <option value="">Any controller</option>
                {deviceOptions(settings.controllers.consoles[c]).map(([uuid, name]) => (
                  <option key={uuid} value={uuid}>{name}</option>
                ))}
              </select>
            </div>
          ))}
          {games.map((g) => (
            <div className="opt-row" key={g.id}>
              <label>{g.name}</label>
              <select value={settings.controllers.games[g.id]?.uuid ?? ""} onChange={(e) => setPref("games", g.id, e.target.value)}>
                <option value="">Same as {g.platform}</option>
                {deviceOptions(settings.controllers.games[g.id]).map(([uuid, name]) => (
                  <option key={uuid} value={uuid}>{name}</option>
                ))}
              </select>
            </div>
          ))}
        </div>
        <p className="dim">If the chosen controller isn't connected, any controller works until it is.</p>
        <label className="opt">
          <input type="checkbox" checked={settings.background_input} onChange={(e) => save({ ...settings, background_input: e.target.checked })} />
          Keep reading controllers when the window isn't focused
        </label>
        <div className="opt-row">
          <label>Controller mode</label>
          <select value={settings.controller_mode} onChange={(e) => save({ ...settings, controller_mode: e.target.value as Settings["controller_mode"] })}>
            <option value="standard">Standard</option>
            <option value="compat">Compatibility (adapters and clones)</option>
            <option value="nodinput">Without DirectInput (if controllers take minutes to show up)</option>
          </select>
        </div>
        <p className="dim">
          Try another mode if a controller doesn't show up, shows up late or acts strangely.
          {report && report.mode !== settings.controller_mode && <b> Restart Metro to switch to this mode.</b>}
        </p>
        <button className="ghost" onClick={() => setShowReport(!showReport)}>
          {showReport ? "Hide" : "Show"} controller details
        </button>
        {showReport && (
          <div className="dim">
            {!report ? (
              <p>Controllers haven't started yet.</p>
            ) : (
              <>
                <p>
                  {report.devices.length} device{report.devices.length === 1 ? "" : "s"} found
                  {" "}({report.mode} mode, {report.mappings} layouts known):
                </p>
                <ul>
                  {report.devices.map((d, i) => (
                    <li key={i}>
                      {d.name || "(no name)"} · {d.layout ? "known layout" : "no layout: buttons by number"} · {d.open ? "reading" : "not open"} ·{" "}
                      <code>{d.guid}</code>
                    </li>
                  ))}
                </ul>
                {report.slow.length > 0 && (
                  <>
                    <p>Slow:</p>
                    <ul>
                      {report.slow.map((e, i) => (
                        <li key={i}>{e}</li>
                      ))}
                    </ul>
                  </>
                )}
                {report.errors.length > 0 && (
                  <>
                    <p>Problems:</p>
                    <ul>
                      {report.errors.map((e, i) => (
                        <li key={i}>{e}</li>
                      ))}
                    </ul>
                  </>
                )}
              </>
            )}
          </div>
        )}
      </section>

      {/* ---------------- hotkeys ---------------- */}
      <section className="opt-section">
        <h3>Hotkeys</h3>
        <div className="bind-table">
          <div className="bind-row head">
            <span>Action</span>
            <span>Keyboard</span>
            <span>Controller</span>
            <span />
          </div>
          {info.hotkeys.map((h) => {
            const combos = settings.hotkeys[h] ?? [];
            return (
              <div className="bind-row" key={h}>
                <span>{HOTKEY_NAMES[h] ?? h}</span>
                {(["key", "pad"] as const).map((device) => {
                  const c: Capture = { kind: "hotkey", action: h, device };
                  const text = combos.filter((cb) => (device === "key" ? cb.every(isKey) : !cb.every(isKey))).map((cb) => cb.map(inputName).join(" + ")).join(", ") || "—";
                  return (
                    <button key={device} className={"bind" + (capturing(c) ? " capturing" : "")} onClick={() => setCapture(c)}>
                      {capturing(c) ? (device === "key" ? "Press a key…" : "Hold the buttons, then let go… (Esc cancels)") : text}
                    </button>
                  );
                })}
                <span className="row-actions">
                  <button
                    className="link"
                    onClick={() => save({ ...settings, hotkeys: { ...settings.hotkeys, [h]: [] } })}
                  >
                    clear
                  </button>
                </span>
              </div>
            );
          })}
        </div>
        <p className="dim">A controller hotkey can be a combination (e.g. Select + L); its buttons don't reach the game while it's held.</p>
      </section>

      {/* ---------------- fast forward ---------------- */}
      <section className="opt-section">
        <h3>Fast forward</h3>
        <div className="opt-row">
          <label>Speed</label>
          <select value={settings.fast_forward.speed} onChange={(e) => save({ ...settings, fast_forward: { speed: Number(e.target.value) } })}>
            {[1.5, 2, 3, 4, 6, 8, 16].map((n) => (
              <option key={n} value={n}>{n}×</option>
            ))}
          </select>
        </div>
        <p className="dim">Sound is muted while fast forwarding.</p>
      </section>
    </div>
  );
}
