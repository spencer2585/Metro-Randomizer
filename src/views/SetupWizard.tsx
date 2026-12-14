import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import { api, CoreProgress, errText, GameEntry, RomCheck } from "../api";
import Modal from "./Modal";

type Step = "rom" | "core" | "done";

export default function SetupWizard({
  game,
  onClose,
  onPlay,
}: {
  game: GameEntry;
  onClose: () => void;
  onPlay: (g: GameEntry) => void;
}) {
  // Start at the first thing that's missing (or at the ROM step when changing ROMs).
  const [step, setStep] = useState<Step>(game.rom && !game.core_installed ? "core" : "rom");
  const [current, setCurrent] = useState(game);

  const refresh = async () => {
    const list = await api.libraryList();
    const g = list.find((x) => x.id === game.id)!;
    setCurrent(g);
    return g;
  };

  const pc = game.platform === "PC";
  const steps: [Step, string][] = pc
    ? [
        ["rom", "Ship of Harkinian"],
        ["done", "Done"],
      ]
    : [
        ["rom", "ROM"],
        ["core", "Emulator core"],
        ["done", "Done"],
      ];
  const idx = steps.findIndex(([s]) => s === step);

  return (
    <Modal title={`Set up ${game.name}`} onClose={onClose} wide>
      <ol className="stepper">
        {steps.map(([s, label], i) => (
          <li key={s} className={i < idx ? "past" : i === idx ? "now" : ""}>
            <span>{i + 1}</span>
            {label}
          </li>
        ))}
      </ol>

      {step === "rom" && pc && (
        <SohSetup
          game={current}
          onDone={async () => {
            await refresh();
            setStep("done");
          }}
        />
      )}
      {step === "rom" && !pc && (
        <RomStep
          game={current}
          onDone={async () => {
            const g = await refresh();
            setStep(g.core_installed ? "done" : "core");
          }}
        />
      )}
      {step === "core" && (
        <CoreStep
          game={current}
          onDone={async () => {
            await refresh();
            setStep("done");
          }}
        />
      )}
      {step === "done" && (
        <div className="step">
          <div className="done-mark">✓</div>
          <h3>{current.name} is ready</h3>
          {current.rom && !current.rom.rando_ready && current.rom.note && (
            <div className="banner warn">{current.rom.note}</div>
          )}
          <div className="modal-actions">
            <div className="spacer" />
            <button className="ghost" onClick={onClose}>
              Back to Library
            </button>
            <button className="primary" onClick={() => onPlay(current)}>
              ▶ Test play
            </button>
          </div>
        </div>
      )}
    </Modal>
  );
}

function RomStep({ game, onDone }: { game: GameEntry; onDone: () => void }) {
  const [path, setPath] = useState<string | null>(null);
  const [check, setCheck] = useState<RomCheck | null>(null);
  const [hover, setHover] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const choose = useRef<(p: string) => void>(() => {});

  choose.current = async (p: string) => {
    setPath(p);
    setCheck(null);
    setError("");
    try {
      setCheck(await api.checkRom(game.id, p));
    } catch (e) {
      setError(errText(e));
    }
  };

  // Native file drag & drop (gives real file paths, unlike HTML drop events).
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    getCurrentWebview()
      .onDragDropEvent((ev) => {
        const p = ev.payload;
        if (p.type === "enter" || p.type === "over") setHover(true);
        else if (p.type === "leave") setHover(false);
        else if (p.type === "drop") {
          setHover(false);
          if (p.paths.length) choose.current(p.paths[0]);
        }
      })
      .then((u) => (unlisten = u));
    return () => unlisten?.();
  }, []);

  const browse = async () => {
    const p = await open({
      multiple: false,
      directory: false,
      filters: [{ name: game.platform === "PC" ? "Program" : `${game.platform} ROM`, extensions: game.rom_exts }],
    });
    if (typeof p === "string") choose.current(p);
  };

  const install = async () => {
    if (!path) return;
    setBusy(true);
    try {
      await api.installRom(game.id, path);
      onDone();
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const fileName = path?.split(/[\\/]/).pop();
  const pc = game.platform === "PC";

  return (
    <div className="step">
      {pc ? (
        <p className="lead">
          Pick <code>soh.exe</code> in the folder where you extracted Ship of Harkinian (version 9.3.2). It must have
          already made its game data from your ROM (<code>oot.o2r</code>). It stays where it is; each run gets its own
          settings and saves.
        </p>
      ) : (
      <p className="lead">
        Drop your {game.name} ROM here (<code>.{game.rom_exts.join("  .")}</code>). It gets copied into the app's data
        folder, so the original can stay wherever it is.
      </p>
      )}
      <div className={"dropzone" + (hover ? " hover" : "")} onClick={browse}>
        <div className="dz-icon">⬇</div>
        <div>
          <strong>{pc ? "Drag soh.exe here" : "Drag a ROM file here"}</strong>
          <div className="dim">or click to browse</div>
        </div>
      </div>

      {path && (
        <div className={"check " + (check ? (check.ok ? (check.verified && check.rando_ready ? "ok" : "warn") : "bad") : "")}>
          <div className="check-file">{fileName}</div>
          {!check && !error && <div className="dim">Checking…</div>}
          {check && (
            <>
              {check.label && <div className="check-label">{check.label}</div>}
              <div>{check.message}</div>
            </>
          )}
        </div>
      )}
      {error && <div className="banner error">{error}</div>}

      <div className="modal-actions">
        <div className="spacer" />
        <button className="primary" disabled={!check?.ok || busy} onClick={install}>
          {busy ? "Copying…" : pc ? "Use this program" : "Use this ROM"}
        </button>
      </div>
    </div>
  );
}

function CoreStep({ game, onDone }: { game: GameEntry; onDone: () => void }) {
  const [progress, setProgress] = useState<CoreProgress | null>(null);
  const [error, setError] = useState("");
  const [running, setRunning] = useState(false);
  const started = useRef(false);

  const start = async () => {
    setRunning(true);
    setError("");
    try {
      await api.installCore(game.id);
      onDone();
    } catch (e) {
      setError(errText(e));
    } finally {
      setRunning(false);
    }
  };

  useEffect(() => {
    const un = listen<CoreProgress>("core-progress", (e) => setProgress(e.payload));
    // Kick off automatically, once (StrictMode runs effects twice in dev).
    if (!game.core_installed && !started.current) {
      started.current = true;
      start();
    } else if (game.core_installed) {
      onDone();
    }
    return () => {
      un.then((f) => f());
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const pct = progress?.total ? Math.round((progress.downloaded / progress.total) * 100) : null;
  const mb = (n: number) => (n / 1048576).toFixed(1);

  return (
    <div className="step">
      <p className="lead">
        {game.name} runs on the <strong>{game.core}</strong> libretro core. Downloading it from the libretro buildbot.
      </p>
      <div className="progress">
        <div className="bar" style={{ width: `${pct ?? (running ? 15 : 0)}%` }} />
      </div>
      <div className="dim">
        {progress
          ? `${mb(progress.downloaded)}${progress.total ? ` / ${mb(progress.total)}` : ""} MB`
          : running
            ? "Connecting…"
            : ""}
      </div>
      {error && (
        <>
          <div className="banner error">{error}</div>
          <p className="dim">
            You can also place <code>{game.core}_libretro</code> in the <code>cores</code> folder inside the data
            folder yourself, then retry.
          </p>
          <div className="modal-actions">
            <div className="spacer" />
            <button className="primary" onClick={start} disabled={running}>
              Retry
            </button>
          </div>
        </>
      )}
    </div>
  );
}

/** Ship of Harkinian: download the app's Metro build (or use your own), then make its
 *  game data from your OoT ROM if it hasn't yet. */
function SohSetup({ game, onDone }: { game: GameEntry; onDone: () => void }) {
  type Phase = "choose" | "own" | "downloading" | "rom" | "extracting";
  const [phase, setPhase] = useState<Phase>("choose");
  const [exe, setExe] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [progress, setProgress] = useState<CoreProgress | null>(null);
  const [hover, setHover] = useState(false);
  const dropTo = useRef<(p: string) => void>(() => {});

  useEffect(() => {
    const un = listen<CoreProgress>("core-progress", (e) => setProgress(e.payload));
    let unDrop: (() => void) | undefined;
    getCurrentWebview()
      .onDragDropEvent((ev) => {
        const p = ev.payload;
        if (p.type === "enter" || p.type === "over") setHover(true);
        else if (p.type === "leave") setHover(false);
        else if (p.type === "drop") {
          setHover(false);
          if (p.paths.length) dropTo.current(p.paths[0]);
        }
      })
      .then((u) => (unDrop = u));
    return () => {
      un.then((f) => f());
      unDrop?.();
    };
  }, []);

  // With a soh.exe: make the game data if it's missing, then add it to the library.
  const useExe = async (path: string) => {
    setExe(path);
    setError("");
    try {
      if (await api.sohNeedsGameData(path)) {
        setPhase("rom");
        return;
      }
      await api.installRom(game.id, path);
      onDone();
    } catch (e) {
      setError(errText(e));
    }
  };

  const download = async () => {
    setPhase("downloading");
    setError("");
    setProgress(null);
    try {
      await useExe(await api.sohDownload(game.id));
    } catch (e) {
      setError(errText(e));
      setPhase("choose");
    }
  };

  const extract = async (rom: string) => {
    if (!exe) return;
    setPhase("extracting");
    setError("");
    try {
      await api.sohExtract(exe, rom);
      await api.installRom(game.id, exe);
      onDone();
    } catch (e) {
      setError(errText(e));
      setPhase("rom");
    }
  };

  const pickExe = async () => {
    const p = await open({ multiple: false, directory: false, filters: [{ name: "Ship of Harkinian", extensions: ["exe"] }] });
    if (typeof p === "string") useExe(p);
  };
  const pickRom = async () => {
    const p = await open({ multiple: false, directory: false, filters: [{ name: "Ocarina of Time ROM", extensions: ["z64", "n64", "v64"] }] });
    if (typeof p === "string") extract(p);
  };
  dropTo.current = phase === "own" ? useExe : phase === "rom" ? extract : () => {};

  const pct = progress?.total ? Math.round((progress.downloaded / progress.total) * 100) : null;
  const mb = (n: number) => (n / 1048576).toFixed(1);
  // Dev builds of the app usually run a local Metro build.
  const ownFirst = import.meta.env.DEV;

  return (
    <div className="step">
      {phase === "choose" && (
        <>
          <p className="lead">
            Ocarina of Time runs on Ship of Harkinian, a PC version of the game. The app uses its own build of it (Metro),
            which draws inside the app.
          </p>
          <div className="choice-list">
            <button className={"choice" + (ownFirst ? "" : " primary")} onClick={download}>
              <strong>Set it up for me</strong>
              <span className="dim">Downloads the right version, then asks for your OoT ROM.</span>
            </button>
            <button className={"choice" + (ownFirst ? " primary" : "")} onClick={() => setPhase("own")}>
              <strong>Use my own install</strong>
              <span className="dim">A Metro build you already have (for example a dev build).</span>
            </button>
          </div>
        </>
      )}

      {phase === "own" && (
        <>
          <p className="lead">
            Pick <code>soh.exe</code> in your Metro build's folder. It stays where it is; each run gets its own settings and
            saves.
          </p>
          <div className={"dropzone" + (hover ? " hover" : "")} onClick={pickExe}>
            <div className="dz-icon">⬇</div>
            <div>
              <strong>Drag soh.exe here</strong>
              <div className="dim">or click to browse</div>
            </div>
          </div>
          <div className="modal-actions">
            <button className="ghost" onClick={() => setPhase("choose")}>
              Back
            </button>
          </div>
        </>
      )}

      {phase === "downloading" && (
        <>
          <p className="lead">Downloading Ship of Harkinian (Metro build)…</p>
          <div className="progress">
            <div className="bar" style={{ width: `${pct ?? 10}%` }} />
          </div>
          <div className="dim">{progress ? `${mb(progress.downloaded)}${progress.total ? ` / ${mb(progress.total)}` : ""} MB` : "Connecting…"}</div>
        </>
      )}

      {phase === "rom" && (
        <>
          <p className="lead">
            Ship of Harkinian makes its game data from your own Ocarina of Time ROM (<code>.z64 .n64 .v64</code>, the N64 or
            GameCube versions). The ROM isn't changed or copied.
          </p>
          <div className={"dropzone" + (hover ? " hover" : "")} onClick={pickRom}>
            <div className="dz-icon">⬇</div>
            <div>
              <strong>Drag your OoT ROM here</strong>
              <div className="dim">or click to browse</div>
            </div>
          </div>
        </>
      )}

      {phase === "extracting" && (
        <>
          <p className="lead">Making the game data… Ship of Harkinian shows its progress in its own window.</p>
          <div className="progress">
            <div className="bar indeterminate" />
          </div>
        </>
      )}

      {error && <div className="banner error">{error}</div>}
    </div>
  );
}
