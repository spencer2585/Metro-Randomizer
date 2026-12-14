import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, EmuStatus, errText, ExternalStatus, Notice, RegionInfo } from "../api";

/** One line in the on-screen feed. */
interface FeedLine {
  id: number;
  text: string;
  tone: "sent" | "received" | "goal";
}

function noticeLine(n: Notice): { text: string; tone: FeedLine["tone"] } {
  switch (n.kind) {
    case "sent":
      return { text: `Found ${n.item} for ${n.to}`, tone: "sent" };
    case "received":
      return { text: `Got ${n.item} from ${n.from}`, tone: "received" };
    case "goal":
      return { text: `${n.game} goal complete!`, tone: "goal" };
    case "run_complete":
      return { text: "Run complete!", tone: "goal" };
    case "door":
      return { text: `→ ${n.to} · ${n.door}`, tone: "received" };
    case "spawn_unlocked":
      return { text: `Teleport unlocked: ${n.name} (${n.game})`, tone: "goal" };
    case "teleport":
      return { text: `Teleport → ${n.game} · ${n.name}`, tone: "received" };
  }
}
import { createInput } from "../game/input";
import Modal from "./Modal";
import Options from "./Options";
import MapView from "./MapView";
import { createScreen } from "../game/screen";

export default function Play({ onExit }: { onExit: () => void }) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [aspect, setAspect] = useState(1.5);
  const [status, setStatus] = useState<EmuStatus | null>(null);
  const [shownFps, setShownFps] = useState(0);
  const [toast, setToast] = useState<{ text: string; id: number } | null>(null);
  const [debug, setDebug] = useState(false);
  const [showMap, setShowMap] = useState(false);
  // Options over the game: the game is paused and gets no input meanwhile.
  const [optionsOpen, setOptionsOpen] = useState(false);
  const pausedBeforeOptions = useRef(false);
  const openOptions = useCallback(() => {
    pausedBeforeOptions.current = !!statusRef.current?.paused;
    api.setInputBlocked(true);
    api.setPaused(true);
    setOptionsOpen(true);
  }, []);
  const closeOptions = useCallback(() => {
    setOptionsOpen(false);
    api.setInputBlocked(false);
    if (!pausedBeforeOptions.current) api.setPaused(false);
  }, []);
  useEffect(() => () => void api.setInputBlocked(false), []);

  // Fullscreen: the window fills the screen and the bar is hidden. F11 toggles; Esc
  // (the back hotkey) leaves fullscreen first instead of quitting.
  const [fullscreen, setFullscreen] = useState(false);
  const fullscreenRef = useRef(false);
  const toggleFullscreen = useCallback((on?: boolean) => {
    const next = on ?? !fullscreenRef.current;
    fullscreenRef.current = next;
    setFullscreen(next);
    api.setFullscreen(next).catch(() => {});
  }, []);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.code === "F11") {
        e.preventDefault();
        toggleFullscreen();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      if (fullscreenRef.current) api.setFullscreen(false).catch(() => {});
    };
  }, [toggleFullscreen]);
  const [slot, setSlot] = useState(1);
  const statusRef = useRef<EmuStatus | null>(null);
  statusRef.current = status;
  const [feed, setFeed] = useState<FeedLine[]>([]);
  const seenSeq = useRef(0);
  const embedRef = useRef<HTMLDivElement>(null);
  const shownExternal = status?.shown_external ?? null;

  // The external game's connection notice shows for a few seconds when it changes (or
  // when its pill is clicked), and all the time only while that game is on screen.
  const NOTICE_MS = 5000;
  const [noticeUntil, setNoticeUntil] = useState<Record<string, number>>({});
  const noticeKeys = useRef<Record<string, string>>({});
  const revealNotice = useCallback((id: string) => {
    setNoticeUntil((u) => ({ ...u, [id]: Date.now() + NOTICE_MS }));
  }, []);
  useEffect(() => {
    for (const x of status?.external ?? []) {
      const key = `${x.connected}|${x.playing}|${x.message}|${x.warning ?? ""}`;
      if (noticeKeys.current[x.id] !== key) {
        noticeKeys.current[x.id] = key;
        revealNotice(x.id);
      }
    }
  }, [status, revealNotice]);
  const noticeGames = (status?.external ?? []).filter(
    (x) => (!x.playing || x.warning) && (shownExternal === x.id || (noticeUntil[x.id] ?? 0) > Date.now()),
  );

  // The external game (Ship of Harkinian) draws in its own child window: keep it over
  // the embed area while it's on screen, hidden otherwise. Re-placed on every status
  // poll too, since SoH's window first appears covering the whole app.
  useEffect(() => {
    const place = () => {
      const el = embedRef.current;
      // Hidden under Options too (its window would cover them).
      if (!shownExternal || !el || optionsOpen) {
        api.embedPlace(null);
        return;
      }
      const r = el.getBoundingClientRect();
      const k = window.devicePixelRatio || 1;
      api.embedPlace({ x: r.left * k, y: r.top * k, width: r.width * k, height: r.height * k });
    };
    place();
    const obs = new ResizeObserver(place);
    if (embedRef.current) obs.observe(embedRef.current);
    window.addEventListener("resize", place);
    return () => {
      obs.disconnect();
      window.removeEventListener("resize", place);
    };
  }, [shownExternal, status, optionsOpen]);

  useEffect(() => () => void api.embedPlace(null), []);

  // Door runs switch to/from the external game on their own: keyboard follows the screen.
  const firstShown = useRef(true);
  useEffect(() => {
    if (firstShown.current) {
      firstShown.current = false;
      if (!shownExternal) return;
    }
    api.embedFocus(!!shownExternal);
  }, [shownExternal]);

  // New session messages go into the feed and fade out after a few seconds.
  useEffect(() => {
    const fresh = (status?.notices ?? []).filter(([seq]) => seq > seenSeq.current);
    if (!fresh.length) return;
    seenSeq.current = fresh[fresh.length - 1][0];
    setFeed((f) => [...f, ...fresh.map(([seq, n]) => ({ id: seq, ...noticeLine(n) }))].slice(-5));
    const ids = fresh.map(([seq]) => seq);
    setTimeout(() => setFeed((f) => f.filter((l) => !ids.includes(l.id))), 5000);
  }, [status]);

  const say = useCallback((text: string) => setToast({ text, id: Date.now() }), []);

  useEffect(() => {
    if (!toast) return;
    const t = setTimeout(() => setToast(null), 1800);
    return () => clearTimeout(t);
  }, [toast]);

  // Frame pump + input, one loop per display refresh.
  useEffect(() => {
    const screen = createScreen(canvasRef.current!, (w, h) => setAspect(w / h));
    const input = createInput();
    let raf = 0;
    const tick = () => {
      input.poll();
      screen.pull();
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);

    let lastT = performance.now();
    const statusTimer = setInterval(async () => {
      setStatus(await api.status());
      const now = performance.now();
      setShownFps((screen.takeShown() * 1000) / (now - lastT));
      lastT = now;
    }, 500);

    return () => {
      cancelAnimationFrame(raf);
      clearInterval(statusTimer);
      input.stop();
    };
  }, []);

  const switchTo = useCallback(
    async (id: string) => {
      try {
        await api.switchGame(id);
        const s = await api.status();
        setStatus(s);
        say(`→ ${s.games.find((g) => g.id === id)?.name ?? id}`);
      } catch (e) {
        say(errText(e));
      }
    },
    [say],
  );

  // Stopping: if SoH's settings were changed in this run, ask whether new runs get them too.
  const [askSettings, setAskSettings] = useState<string | null>(null);
  const exit = useCallback(async () => {
    const run = statusRef.current?.run ?? null;
    await api.playStop();
    if (run) {
      const changed = await api.runChangedSettings(run).catch(() => [] as string[]);
      if (changed.length) {
        setAskSettings(run);
        return;
      }
    }
    onExit();
  }, [onExit]);
  const keepSettings = useCallback(
    async (asDefault: boolean) => {
      if (askSettings) await api.runKeepSettings(askSettings, asDefault).catch(() => {});
      setAskSettings(null);
      onExit();
    },
    [askSettings, onExit],
  );

  // Hotkeys are read by the backend (bindable in Options); it tells us about the
  // ones that are the window's business.
  useEffect(() => {
    const off = listen<string>("hotkey", async (e) => {
      switch (e.payload) {
        case "debug":
          setDebug((d) => !d);
          break;
        case "map":
          setShowMap((m) => !m);
          break;
        case "fullscreen":
          toggleFullscreen();
          break;
        case "back":
          if (fullscreenRef.current) toggleFullscreen(false);
          else exit();
          break;
        case "switch_blocked":
          say("Games change through doors in this run");
          break;
        case "switched": {
          const s = await api.status();
          setStatus(s);
          say(`→ ${s.games.find((g) => g.id === s.active)?.name ?? ""}`);
          break;
        }
      }
    });
    return () => {
      off.then((f) => f());
    };
  }, [exit, say, toggleFullscreen]);

  const active = status?.games.find((g) => g.id === status.active);

  return (
    <div className={"play" + (debug ? " with-debug" : "") + (fullscreen ? " fullscreen" : "")}>
      <header className="play-bar">
        <button className="ghost" onClick={exit}>
          ← Back
        </button>
        <div className="game-pills">
          {status?.games.map((g) => {
            const p = status.progress.find((x) => x.id === g.id);
            return (
              <button
                key={g.id}
                className={(g.id === status.active && !status.shown_external ? "pill on" : "pill") + (status.doors ? " locked" : "")}
                onClick={() => (status.doors ? say("Games change through doors in this run") : switchTo(g.id))}
                title={p ? `${p.checked}/${p.locations} locations checked` + (p.pending ? ` · ${p.pending} item(s) waiting` : "") : undefined}
              >
                {g.name}
                {p?.goal && <span className="pill-goal">✓</span>}
                {!!p?.pending && <span className="pill-count">{p.pending}</span>}
              </button>
            );
          })}
          {status?.external.map((x) => {
            const p = status.progress.find((g) => g.id === x.id);
            return (
              <button
                key={x.id}
                className={
                  "pill external" +
                  (status.shown_external === x.id ? " on" : "") +
                  (x.playing ? " live" : x.connected ? " waiting" : " off")
                }
                title={x.message + (p ? ` · ${p.checked}/${p.locations} locations checked` : "")}
                onClick={() =>
                  // Door runs: games change through doors, so the pill only brings back the notice.
                  status.doors ? revealNotice(x.id) : api.showExternal(x.id).catch((e) => say(errText(e)))
                }
              >
                <span className="dot" />
                {x.name}
                {p?.goal && <span className="pill-goal">✓</span>}
                {!!p?.pending && <span className="pill-count">{p.pending}</span>}
              </button>
            );
          })}
        </div>
        <div className="spacer" />
        <button className="ghost" onClick={() => api.setPaused(!status?.paused)}>
          {status?.paused ? "Resume" : "Pause"}
        </button>
        {!status?.doors && (
          <>
            <select value={slot} onChange={(e) => setSlot(Number(e.target.value))} title="Save state slot">
              {[1, 2, 3, 4, 5].map((n) => (
                <option key={n} value={n}>
                  Slot {n}
                </option>
              ))}
            </select>
            <button
              className="ghost"
              onClick={() => api.saveState(slot).then(() => say(`Saved slot ${slot}`), (e) => say(errText(e)))}
            >
              Save state
            </button>
            <button
              className="ghost"
              onClick={() => api.loadState(slot).then(() => say(`Loaded slot ${slot}`), (e) => say(errText(e)))}
            >
              Load state
            </button>
          </>
        )}
        {status?.doors && (
          <>
            <button className={"ghost" + (showMap ? " on" : "")} onClick={() => setShowMap((m) => !m)} title="M">
              Map
            </button>
            <button className="ghost" onClick={() => api.openMapWindow().catch((e) => say(errText(e)))} title="Open the map in its own window">
              ⧉ Pop out map
            </button>
          </>
        )}
        <button className="ghost" onClick={() => toggleFullscreen(true)} title="F11 (Esc or F11 to leave)">
          ⛶ Fullscreen
        </button>
        <button className="ghost" onClick={openOptions} title="Controls and settings (the game pauses meanwhile)">
          ⚙ Options
        </button>
      </header>

      <div className="play-main">
        <div className="stage">
          {!!noticeGames.length && status?.run && (
            <ExternalPanel
              run={status.run}
              games={noticeGames}
              alone={false}
              feed={[]}
              say={say}
            />
          )}
          <div className="embed-area" ref={embedRef} hidden={!shownExternal} />
          <div
            className="screen"
            hidden={!!shownExternal}
            style={{ aspectRatio: String(aspect), width: `min(100%, calc((100vh - ${fullscreen ? 0 : 120}px) * ${aspect}))` }}
          >
            <canvas ref={canvasRef} />
            {/* Overlay: plain HTML drawn over the game. */}
            <div className="overlay">
              <div className="badge">
                {active ? active.name : "Loading…"}
                {status?.paused ? " · paused" : ""}
              </div>
              <div className="feed">
                {feed.map((l) => (
                  <div key={l.id} className={"feed-line " + l.tone}>
                    {l.text}
                  </div>
                ))}
              </div>
              {status?.run_complete && <div className="run-done">Run complete</div>}
              {status?.preparing && <div className="preparing">Getting {status.preparing} ready…</div>}
              {status?.fast_forward && <div className="ff-badge">▶▶ {status.fast_forward_speed}×</div>}
              {status?.controller_missing && (
                <div className="pad-missing">{status.controller_missing} isn't connected: any controller works for now</div>
              )}
              {showMap && status?.doors && status.run && (
                <div className="map-overlay" onPointerDown={(e) => e.stopPropagation()}>
                  <MapView runId={status.run} live compact />
                </div>
              )}
              {toast && (
                <div className="toast" key={toast.id}>
                  {toast.text}
                </div>
              )}
            </div>
          </div>
        </div>
        {debug && <DebugPanel status={status} shownFps={shownFps} />}
      </div>
      {askSettings && (
        <Modal title="Keep these settings?" onClose={() => keepSettings(false)}>
          <p>You changed Ship of Harkinian's settings during this run.</p>
          <p className="dim">Use them for new runs too, or keep them for this run only? Runs you already have keep their own.</p>
          <div className="modal-actions">
            <button onClick={() => keepSettings(false)}>This run only</button>
            <div className="spacer" />
            <button className="primary" onClick={() => keepSettings(true)}>
              Use for new runs too
            </button>
          </div>
        </Modal>
      )}
      {optionsOpen && (
        <Modal title="Options" onClose={closeOptions} className="play-options">
          <Options />
          <div className="modal-actions">
            <div className="spacer" />
            <button className="primary" onClick={closeOptions}>
              Back to the game
            </button>
          </div>
        </Modal>
      )}
    </div>
  );
}

/** Games that run in their own window (Ship of Harkinian): how they're connected. */
function ExternalPanel({
  run,
  games,
  alone,
  feed,
  say,
}: {
  run: string;
  games: ExternalStatus[];
  alone: boolean;
  feed: FeedLine[];
  say: (t: string) => void;
}) {
  return (
    <div className={"external-panel" + (alone ? " alone" : "")}>
      {games.map((g) => (
        <div key={g.id} className={"external-game" + (g.playing ? " live" : g.connected ? " waiting" : " off")}>
          <span className="dot" />
          <div className="external-text">
            <strong>{g.name}</strong>
            {alone && <span className="external-sub">plays in its own window</span>}
            <div>{g.message}</div>
            {g.warning && <div className="external-warning">{g.warning}</div>}
          </div>
          {!g.connected && (
            <button
              onClick={() =>
                api.runLaunchExternal(run, g.id).then(
                  (started) => say(started ? `Starting ${g.name}…` : `${g.name} is already running`),
                  (e) => say(errText(e)),
                )
              }
            >
              Launch {g.name}
            </button>
          )}
        </div>
      ))}
      {alone && (
        <div className="feed external-feed">
          {feed.map((l) => (
            <div key={l.id} className={"feed-line " + l.tone}>
              {l.text}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

function DebugPanel({ status, shownFps }: { status: EmuStatus | null; shownFps: number }) {
  const [regions, setRegions] = useState<RegionInfo[]>([]);
  const [addr, setAddr] = useState("");
  const [dump, setDump] = useState("");
  const [live, setLive] = useState(true);
  const [pokeAddr, setPokeAddr] = useState("");
  const [pokeBytes, setPokeBytes] = useState("");
  const [msg, setMsg] = useState("");

  const hex = (n: number, w = 8) => "0x" + n.toString(16).toUpperCase().padStart(w, "0");

  useEffect(() => {
    api
      .memoryRegions()
      .then((r) => {
        setRegions(r);
        if (r.length) setAddr(hex(r[0].start));
      })
      .catch(() => setRegions([]));
  }, [status?.active]);

  const read = useCallback(async () => {
    const a = parseInt(addr, 16);
    if (Number.isNaN(a)) return;
    try {
      const bytes = await api.readMemory(a, 128);
      let out = "";
      for (let row = 0; row < bytes.length; row += 16) {
        out +=
          hex(a + row) +
          "  " +
          bytes
            .slice(row, row + 16)
            .map((b) => b.toString(16).toUpperCase().padStart(2, "0"))
            .join(" ") +
          "\n";
      }
      setDump(out);
    } catch (e) {
      setDump(errText(e));
    }
  }, [addr]);

  useEffect(() => {
    read();
    if (!live) return;
    const t = setInterval(read, 100);
    return () => clearInterval(t);
  }, [read, live]);

  const poke = async () => {
    const a = parseInt(pokeAddr, 16);
    const bytes = pokeBytes.trim().split(/[\s,]+/).filter(Boolean).map((b) => parseInt(b, 16));
    if (Number.isNaN(a) || bytes.some(Number.isNaN)) return setMsg("Bad address or bytes");
    try {
      await api.writeMemory(a, bytes);
      setMsg(`Wrote ${bytes.length} byte(s) at ${hex(a)}`);
      read();
    } catch (e) {
      setMsg(errText(e));
    }
  };

  return (
    <aside className="debug">
      <h4>Status</h4>
      <pre className="mono stats">
        {`emulation  ${(status?.fps ?? 0).toFixed(1)} fps\n`}
        {`displayed  ${shownFps.toFixed(1)} fps\n`}
        {`audio      ${status?.audio_ok ? `${(status?.audio_ms ?? 0).toFixed(0)} ms buffered` : "no device"}\n`}
        {`slow frames ${status?.slow_count ?? 0}${status?.slow_last ? `\n  last: ${status.slow_last}` : ""}`}
      </pre>

      <h4>Memory</h4>
      <select
        className="mono"
        onChange={(e) => setAddr(hex(Number(e.target.value)))}
        value={regions.find((r) => hex(r.start) === addr)?.start ?? ""}
      >
        {regions.map((r) => (
          <option key={r.start} value={r.start}>
            {hex(r.start)} · {(r.len / 1024).toFixed(0)} KB {r.name}
          </option>
        ))}
      </select>
      <div className="row">
        <input className="mono" value={addr} onChange={(e) => setAddr(e.target.value)} />
        <label className="live-toggle">
          <input type="checkbox" checked={live} onChange={(e) => setLive(e.target.checked)} /> live
        </label>
      </div>
      <pre className="mono hexdump">{dump}</pre>
      <div className="row">
        <input className="mono" placeholder="address" value={pokeAddr} onChange={(e) => setPokeAddr(e.target.value)} />
        <input className="mono" placeholder="FF 00 12" value={pokeBytes} onChange={(e) => setPokeBytes(e.target.value)} />
        <button className="ghost" onClick={poke}>
          Write
        </button>
      </div>
      {msg && <div className="dim">{msg}</div>}
    </aside>
  );
}
