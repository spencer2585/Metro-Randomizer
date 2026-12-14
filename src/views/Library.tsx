import { useCallback, useEffect, useState } from "react";
import { api, errText, GameEntry } from "../api";
import SetupWizard from "./SetupWizard";
import Modal from "./Modal";

export default function Library({ onPlay }: { onPlay: () => void }) {
  const [games, setGames] = useState<GameEntry[]>([]);
  const [setupFor, setSetupFor] = useState<GameEntry | null>(null);
  const [manage, setManage] = useState<GameEntry | null>(null);
  const [error, setError] = useState("");
  const [launching, setLaunching] = useState<string | null>(null);

  const refresh = useCallback(() => {
    api.libraryList().then(setGames);
  }, []);

  useEffect(() => {
    refresh();
  }, [refresh]);

  const play = async (g: GameEntry) => {
    setLaunching(g.id);
    setError("");
    try {
      await api.playStart(g.id);
      // PC ports open in their own window; the emulator view has nothing to show.
      if (g.platform !== "PC") onPlay();
    } catch (e) {
      setError(errText(e));
    } finally {
      setLaunching(null);
    }
  };

  const ready = games.filter((g) => g.ready).length;

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1>Library</h1>
          <p className="sub">
            {ready} of {games.length} games set up
          </p>
        </div>
      </div>

      {error && <div className="banner error">{error}</div>}

      <div className="grid">
        {games.map((g) => (
          <GameCard
            key={g.id}
            game={g}
            busy={launching === g.id}
            onClick={() => (g.ready ? play(g) : setSetupFor(g))}
            onManage={() => setManage(g)}
          />
        ))}
      </div>

      {setupFor && (
        <SetupWizard
          game={setupFor}
          onClose={() => {
            setSetupFor(null);
            refresh();
          }}
          onPlay={(g) => {
            setSetupFor(null);
            refresh();
            play(g);
          }}
        />
      )}

      {manage && (
        <Modal title={manage.name} onClose={() => setManage(null)}>
          <dl className="facts">
            <dt>{manage.platform === "PC" ? "Program" : "ROM"}</dt>
            <dd>{manage.rom ? manage.rom.label : "not set up"}</dd>
            <dt>Verified</dt>
            <dd>{manage.rom ? (manage.rom.verified ? "yes" : "no (unrecognised version)") : "-"}</dd>
            <dt>Randomizer</dt>
            <dd>{manage.rom ? (manage.rom.rando_ready ? "supported" : "not supported with this ROM") : "-"}</dd>
            {manage.platform !== "PC" && (
              <>
                <dt>Core</dt>
                <dd>
                  {manage.core} {manage.core_installed ? "(installed)" : "(not installed)"}
                </dd>
              </>
            )}
          </dl>
          {manage.rom?.note && <div className="banner warn">{manage.rom.note}</div>}
          <div className="modal-actions">
            <button
              className="ghost danger"
              onClick={async () => {
                await api.removeGame(manage.id);
                setManage(null);
                refresh();
              }}
            >
              Remove setup
            </button>
            <div className="spacer" />
            <button
              className="ghost"
              onClick={() => {
                const g = manage;
                setManage(null);
                setSetupFor(g);
              }}
            >
              {manage.platform === "PC" ? "Change program" : "Change ROM"}
            </button>
            {manage.ready && (
              <button
                className="primary"
                onClick={() => {
                  const g = manage;
                  setManage(null);
                  play(g);
                }}
              >
                Test play
              </button>
            )}
          </div>
        </Modal>
      )}
    </div>
  );
}

// Box art is fetched once per game/ROM version and cached for the session.
const artCache = new Map<string, Promise<string | null>>();
function useArt(game: GameEntry) {
  const key = `${game.id}|${game.rom?.label ?? ""}`;
  const [art, setArt] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    if (!artCache.has(key)) artCache.set(key, api.libraryArt(game.id).catch(() => null));
    artCache.get(key)!.then((a) => alive && setArt(a));
    return () => {
      alive = false;
    };
  }, [key, game.id]);
  return art;
}

function GameCard({
  game,
  busy,
  onClick,
  onManage,
}: {
  game: GameEntry;
  busy: boolean;
  onClick: () => void;
  onManage: () => void;
}) {
  const [c1, c2] = game.colors;
  const art = useArt(game);
  const warn = game.rom && !game.rom.rando_ready;
  return (
    <div className={"card" + (game.ready ? "" : " unset")}>
      <button
        className={"card-art" + (art ? " has-art" : "")}
        style={{ background: `linear-gradient(135deg, ${c1}, ${c2})` }}
        onClick={onClick}
      >
        {art && (
          <>
            <span className="art-blur" style={{ backgroundImage: `url(${art})` }} />
            <img className="art-img" src={art} alt="" draggable={false} />
          </>
        )}
        <span className="platform">{game.platform}</span>
        {!art && <span className="card-title">{game.name}</span>}
        <span className="card-cta">{busy ? "Loading…" : game.ready ? "▶ Test play" : "Set up"}</span>
      </button>
      <div className="card-foot">
        <div className="card-meta">
          <div className="card-name">{game.name}</div>
          <span className={"chip " + (game.ready ? (warn ? "warn" : "ok") : "")}>
            {game.ready ? (warn ? "Ready · play only" : "Ready") : "Needs setup"}
          </span>
        </div>
        <button className="icon" title="Manage" onClick={onManage}>
          ⋯
        </button>
      </div>
    </div>
  );
}
