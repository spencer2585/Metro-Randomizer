import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText, GameEntry, GameOption, Placement, PresetInfo, RunInfo, Spoiler } from "../api";
import Modal from "./Modal";
import MapView from "./MapView";

const fmtDate = (secs: number) =>
  new Date(secs * 1000).toLocaleString(undefined, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });

export default function Runs({ onGoLibrary, onPlay }: { onGoLibrary: () => void; onPlay: () => void }) {
  const [runs, setRuns] = useState<RunInfo[]>([]);
  const [games, setGames] = useState<GameEntry[]>([]);
  const [creating, setCreating] = useState(false);
  const [spoilerFor, setSpoilerFor] = useState<RunInfo | null>(null);
  const [mapFor, setMapFor] = useState<RunInfo | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<RunInfo | null>(null);
  const [error, setError] = useState("");
  const [launching, setLaunching] = useState<string | null>(null);

  const refresh = useCallback(() => {
    api.runsList().then(setRuns);
    api.libraryList().then(setGames);
  }, []);
  useEffect(refresh, [refresh]);

  const play = async (run: RunInfo) => {
    setLaunching(run.id);
    setError("");
    try {
      await api.runPlay(run.id);
      onPlay();
    } catch (e) {
      setError(errText(e));
    } finally {
      setLaunching(null);
    }
  };

  const colorsFor = (id: string) => games.find((g) => g.id === id)?.colors ?? ["#445", "#223"];

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1>Runs</h1>
          <p className="sub">Generated randomizer runs. Pick one up where you left off.</p>
        </div>
        {runs.length > 0 && (
          <button className="primary" onClick={() => setCreating(true)}>
            + New run
          </button>
        )}
      </div>

      {error && <div className="banner error">{error}</div>}

      {runs.length === 0 ? (
        <div className="empty">
          <div className="empty-art" aria-hidden>
            <i /> <i />
          </div>
          <h3>No runs yet</h3>
          <p className="dim">Generate one to mix your set-up games together, entrances and all.</p>
          <button className="primary" onClick={() => setCreating(true)}>
            + New run
          </button>
        </div>
      ) : (
        <div className="run-list">
          {runs.map((r) => (
            <div className="run" key={r.id}>
              <div className="run-swatches">
                {r.games.map((g) => (
                  <span
                    key={g.id}
                    className="swatch"
                    title={g.name}
                    style={{ background: `linear-gradient(135deg, ${colorsFor(g.id)[0]}, ${colorsFor(g.id)[1]})` }}
                  />
                ))}
              </div>
              <div className="run-main">
                <div className="run-name">{r.name}</div>
                <div className="dim run-meta">
                  {r.games.map((g) => g.name).join(" + ")} · {r.locations} locations · seed {r.seed.toString(16).slice(-6)}
                </div>
                <div className="dim run-meta">
                  {r.last_played ? `Last played ${fmtDate(r.last_played)}` : `Created ${fmtDate(r.created)}`}
                </div>
                {r.notes?.map((n) => (
                  <div key={n} className="run-note">
                    {n}
                  </div>
                ))}
              </div>
              {r.settings?.doors && (
                <button className="ghost" onClick={() => setMapFor(r)}>
                  Map
                </button>
              )}
              <button className="ghost" onClick={() => setSpoilerFor(r)}>
                Spoiler
              </button>
              <button className="icon" title="Delete run" onClick={() => setConfirmDelete(r)}>
                🗑
              </button>
              <button className="primary" onClick={() => play(r)} disabled={launching === r.id}>
                {launching === r.id ? "Loading…" : r.last_played ? "▶ Continue" : "▶ Play"}
              </button>
            </div>
          ))}
        </div>
      )}

      {creating && (
        <NewRunWizard
          onClose={() => setCreating(false)}
          onGoLibrary={onGoLibrary}
          onCreated={(run, playNow) => {
            setCreating(false);
            refresh();
            if (playNow) play(run);
          }}
        />
      )}
      {mapFor && (
        <Modal title={`Map · ${mapFor.name}`} onClose={() => setMapFor(null)} wide>
          <div className="map-modal">
            <MapView runId={mapFor.id} />
          </div>
        </Modal>
      )}
      {spoilerFor && <SpoilerView run={spoilerFor} onClose={() => setSpoilerFor(null)} />}
      {confirmDelete && (
        <Modal title="Delete run?" onClose={() => setConfirmDelete(null)}>
          <p>
            <strong>{confirmDelete.name}</strong> and its saves will be permanently deleted.
          </p>
          <div className="modal-actions">
            <div className="spacer" />
            <button className="ghost" onClick={() => setConfirmDelete(null)}>
              Cancel
            </button>
            <button
              className="primary danger-fill"
              onClick={async () => {
                try {
                  await api.runDelete(confirmDelete.id);
                } catch (e) {
                  setError(errText(e));
                }
                setConfirmDelete(null);
                refresh();
              }}
            >
              Delete
            </button>
          </div>
        </Modal>
      )}
    </div>
  );
}

function NewRunWizard({
  onClose,
  onGoLibrary,
  onCreated,
}: {
  onClose: () => void;
  onGoLibrary: () => void;
  onCreated: (run: RunInfo, playNow: boolean) => void;
}) {
  const [games, setGames] = useState<GameEntry[]>([]);
  const [presets, setPresets] = useState<PresetInfo[]>([]);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [chosenPreset, setChosenPreset] = useState<Record<string, string>>({});
  const [name, setName] = useState("");
  const [seed, setSeed] = useState("");
  const [doors, setDoors] = useState(false);
  // Each game's option values (game.json "options"), by game id then option id.
  const [optionValues, setOptionValues] = useState<Record<string, Record<string, string | number | boolean>>>({});
  const [start, setStart] = useState("random");
  const [step, setStep] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [created, setCreated] = useState<RunInfo | null>(null);

  useEffect(() => {
    Promise.all([api.libraryList(), api.presetsList()]).then(([list, ps]) => {
      setGames(list);
      setPresets(ps);
      setChosenPreset(Object.fromEntries(list.map((g) => [g.id, ps.find((p) => p.game === g.id)?.id ?? ""])));
      setOptionValues(
        Object.fromEntries(
          list.map((g) => [g.id, Object.fromEntries((ps.find((p) => p.game === g.id)?.options ?? []).map((o) => [o.id, o.default]))]),
        ),
      );
    });
  }, []);

  const hasGenerator = (id: string) => presets.some((p) => p.game === id);
  const toggle = (id: string) =>
    setPicked((p) => {
      const n = new Set(p);
      n.has(id) ? n.delete(id) : n.add(id);
      return n;
    });
  const chosen = useMemo(() => games.filter((g) => picked.has(g.id)), [games, picked]);

  const generate = async () => {
    setBusy(true);
    setError("");
    try {
      const s = seed.trim() ? Number.parseInt(seed.trim(), 10) : undefined;
      const run = await api.runCreate({
        games: chosen.map((g) => ({
          id: g.id,
          preset: chosenPreset[g.id],
          options: optionValues[g.id],
        })),
        name: name.trim() || undefined,
        seed: Number.isFinite(s) ? s : undefined,
        doors,
        start: doors ? start : undefined,
      });
      setCreated(run);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const steps = ["Games", "Options", "Generate"];

  return (
    <Modal title="New run" onClose={onClose} wide>
      <ol className="stepper">
        {steps.map((s, i) => (
          <li key={s} className={i < step ? "past" : i === step ? "now" : ""}>
            <span>{i + 1}</span>
            {s}
          </li>
        ))}
      </ol>

      {step === 0 && (
        <div className="step">
          <p className="lead">Which games go into this run?</p>
          <div className="pick-list">
            {games.map((g) => {
              const enabled = g.ready && hasGenerator(g.id);
              return (
                <label key={g.id} className={"pick" + (enabled ? "" : " disabled")}>
                  <input type="checkbox" disabled={!enabled} checked={picked.has(g.id)} onChange={() => toggle(g.id)} />
                  <span className="swatch" style={{ background: `linear-gradient(135deg, ${g.colors[0]}, ${g.colors[1]})` }} />
                  <span className="pick-name">{g.name}</span>
                  <span className="dim">{!g.ready ? "not set up" : !hasGenerator(g.id) ? "generator coming" : g.platform}</span>
                </label>
              );
            })}
          </div>
          {picked.size > 1 && (
            <div className="banner info">
              Items are shuffled across all {picked.size} games: you'll find some of one game's items in the other.
            </div>
          )}
          {games.some((g) => !g.ready) && (
            <p className="dim">
              Games that aren't set up can't be picked.{" "}
              <a
                onClick={() => {
                  onClose();
                  onGoLibrary();
                }}
              >
                Set them up in the Library
              </a>
              .
            </p>
          )}
          <div className="modal-actions">
            <div className="spacer" />
            <button className="primary" disabled={picked.size === 0} onClick={() => setStep(1)}>
              Next
            </button>
          </div>
        </div>
      )}

      {step === 1 && (
        <div className="step">
          <div className="option-group">
            <h4>Run</h4>
            <div className="opt-row">
              <label>Name</label>
              <input placeholder="optional" value={name} onChange={(e) => setName(e.target.value)} />
            </div>
            <div className="opt-row">
              <label>Seed</label>
              <input placeholder="random" value={seed} onChange={(e) => setSeed(e.target.value.replace(/\D/g, ""))} />
            </div>
            <label className="opt">
              <input type="checkbox" checked={doors} onChange={(e) => setDoors(e.target.checked)} /> Shuffle doors
              {chosen.length > 1 ? " across games" : ""}
            </label>
            {doors && (
              <>
                <div className="opt-row">
                  <label>Start in</label>
                  <select value={start} onChange={(e) => setStart(e.target.value)}>
                    <option value="random">Random</option>
                    {chosen.map((g) => (
                      <option key={g.id} value={g.id}>
                        {g.name}
                      </option>
                    ))}
                  </select>
                </div>
                <div className="dim">
                  Building and dungeon doors lead anywhere, including into the other game. Games change only through
                  doors: no switching with Tab, and save states are off. A game you haven't been to yet plays its
                  opening first; its first door then takes you where you were going.
                </div>
              </>
            )}
          </div>
          {chosen.map((g) => (
            <div className="option-group" key={g.id}>
              <h4>{g.name}</h4>
              <div className="opt-row">
                <label>Preset</label>
                <select value={chosenPreset[g.id]} onChange={(e) => setChosenPreset({ ...chosenPreset, [g.id]: e.target.value })}>
                  {presets
                    .filter((p) => p.game === g.id)
                    .map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.name}
                      </option>
                    ))}
                </select>
              </div>
              {(presets.find((p) => p.game === g.id)?.options ?? []).filter((o) => doors || !o.doors_only).map((o) => (
                <OptionRow
                  key={o.id}
                  option={o}
                  value={optionValues[g.id]?.[o.id]}
                  onChange={(v) => setOptionValues((all) => ({ ...all, [g.id]: { ...all[g.id], [o.id]: v } }))}
                />
              ))}
              <div className="dim">
                {presets.find((p) => p.game === g.id)?.options_note ? `${presets.find((p) => p.game === g.id)?.options_note} ` : ""}
                Changing individual options comes later; presets cover them for now.
              </div>
            </div>
          ))}
          <div className="modal-actions">
            <button className="ghost" onClick={() => setStep(0)}>
              Back
            </button>
            <div className="spacer" />
            <button className="primary" onClick={() => setStep(2)}>
              Next
            </button>
          </div>
        </div>
      )}

      {step === 2 && (
        <div className="step">
          {!created ? (
            <>
              <p className="lead">
                Ready to generate {chosen.map((g) => g.name).join(" + ")}
                {doors ? ", doors shuffled" : ""}.
              </p>
              {error && <div className="banner error">{error}</div>}
              <div className="modal-actions">
                <button className="ghost" onClick={() => setStep(1)} disabled={busy}>
                  Back
                </button>
                <div className="spacer" />
                <button className="primary" onClick={generate} disabled={busy}>
                  {busy ? "Generating…" : "Generate"}
                </button>
              </div>
            </>
          ) : (
            <>
              <div className="done-mark">✓</div>
              <h3>{created.name}</h3>
              <p className="dim center">
                {created.locations} locations filled · seed {created.seed}
                {created.settings?.doors ? ` · doors shuffled, starts in ${created.games.find((g) => g.id === created.settings?.start_game)?.name ?? "?"}` : ""}
              </p>
              <div className="modal-actions">
                <div className="spacer" />
                <button className="ghost" onClick={() => onCreated(created, false)}>
                  Close
                </button>
                <button className="primary" onClick={() => onCreated(created, true)}>
                  ▶ Play now
                </button>
              </div>
            </>
          )}
        </div>
      )}
    </Modal>
  );
}

function SpoilerView({ run, onClose }: { run: RunInfo; onClose: () => void }) {
  const [spoiler, setSpoiler] = useState<Spoiler | null>(null);
  const [revealed, setRevealed] = useState(false);
  const [filter, setFilter] = useState("");
  const [game, setGame] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    if (revealed && !spoiler) api.runSpoiler(run).then(setSpoiler, (e) => setError(errText(e)));
  }, [revealed, spoiler, run]);

  const multi = run.games.length > 1;
  const label = (id: string) => {
    const g = run.games.find((x) => x.id === id);
    return g?.slot_name || g?.name || id;
  };
  const Item = ({ p }: { p: Placement }) => (
    <>
      <strong>{p.item}</strong>
      {multi && p.item_game !== p.game && <span className="tag">{label(p.item_game)}</span>}
    </>
  );
  const Loc = ({ p }: { p: Placement }) => (
    <>
      {multi && <span className="dim">{label(p.game)} · </span>}
      {p.location}
    </>
  );

  const f = filter.toLowerCase();
  const rows =
    spoiler?.placements.filter(
      (p) => (!game || p.game === game) && (!f || p.location.toLowerCase().includes(f) || p.item.toLowerCase().includes(f)),
    ) ?? [];

  return (
    <Modal title={`Spoiler · ${run.name}`} onClose={onClose} wide>
      {!revealed ? (
        <div className="step">
          <p className="lead">This shows where every item is. Reveal it?</p>
          <div className="modal-actions">
            <div className="spacer" />
            <button className="ghost" onClick={onClose}>
              Cancel
            </button>
            <button className="primary" onClick={() => setRevealed(true)}>
              Reveal spoiler
            </button>
          </div>
        </div>
      ) : error ? (
        <div className="banner error">{error}</div>
      ) : !spoiler ? (
        <div className="dim">Loading…</div>
      ) : (
        <div className="spoiler">
          <h4>Playthrough</h4>
          <ol className="spheres">
            {spoiler.playthrough.map((sphere, i) => (
              <li key={i}>
                {sphere.map((p) => (
                  <div key={p.game + p.location}>
                    <Item p={p} /> <span className="dim">·</span> <Loc p={p} />
                  </div>
                ))}
              </li>
            ))}
          </ol>
          {spoiler.doors.length > 0 && (
            <>
              <h4>Doors{spoiler.start_game ? ` · start in ${label(spoiler.start_game)}` : ""}</h4>
              <div className="placements">
                {spoiler.doors
                  .filter((d) => !f || d.from.toLowerCase().includes(f) || d.to.toLowerCase().includes(f))
                  .map((d) => (
                    <div key={d.from_game + d.from} className="placement">
                      <span>
                        {multi && <span className="dim">{label(d.from_game)} · </span>}
                        {d.from}
                      </span>
                      <span>
                        → {multi && d.to_game !== d.from_game && <span className="tag">{label(d.to_game)}</span>} {d.to}
                      </span>
                    </div>
                  ))}
              </div>
              {spoiler.oneways.length > 0 && (
                <>
                  <h4>Warp songs and owls</h4>
                  <div className="placements">
                    {spoiler.oneways.map((d) => (
                      <div key={d.from_game + d.from} className="placement">
                        <span>
                          {multi && <span className="dim">{label(d.from_game)} · </span>}
                          {d.from}
                        </span>
                        <span>
                          → {multi && d.to_game !== d.from_game && <span className="tag">{label(d.to_game)}</span>}{" "}
                          {d.to}
                          {d.side === "inside" && <span className="dim"> (its way out)</span>}
                        </span>
                      </div>
                    ))}
                  </div>
                </>
              )}
            </>
          )}
          <h4>All locations</h4>
          <div className="spoiler-filters">
            <input className="filter" placeholder="Filter locations or items" value={filter} onChange={(e) => setFilter(e.target.value)} />
            {multi && (
              <select value={game} onChange={(e) => setGame(e.target.value)}>
                <option value="">All games</option>
                {run.games.map((g) => (
                  <option key={g.id} value={g.id}>
                    {label(g.id)}
                  </option>
                ))}
              </select>
            )}
          </div>
          <div className="placements">
            {rows.map((p) => (
              <div key={p.game + p.location} className="placement">
                <span>
                  <Loc p={p} />
                </span>
                <span>
                  <Item p={p} />
                </span>
              </div>
            ))}
          </div>
        </div>
      )}
    </Modal>
  );
}

/** One game option, drawn from its game.json description. */
function OptionRow({ option: o, value, onChange }: { option: GameOption; value: string | number | boolean | undefined; onChange: (v: string | number | boolean) => void }) {
  let input: React.ReactNode;
  if (o.type === "choice") {
    input = (
      <select value={String(value ?? o.default)} onChange={(e) => onChange(e.target.value)}>
        {o.random && <option value="random">Random</option>}
        {o.choices.map((c) => (
          <option key={c.id} value={c.id}>
            {c.label}
          </option>
        ))}
      </select>
    );
  } else if (o.type === "number") {
    const snap = (x: number) => Math.max(o.min, Math.min(o.max, o.min + Math.round((x - o.min) / o.step) * o.step));
    input = (
      <>
        <input
          type="number"
          min={o.min}
          max={o.max}
          step={o.step}
          value={Number(value ?? o.default)}
          onChange={(e) => onChange(snap(Number(e.target.value) || 0))}
          style={{ width: 70 }}
        />
        {o.unit ? ` ${o.unit}` : ""}
      </>
    );
  } else {
    input = (
      <label className="check">
        <input type="checkbox" checked={Boolean(value ?? o.default)} onChange={(e) => onChange(e.target.checked)} /> {o.text ?? ""}
      </label>
    );
  }
  return (
    <div className="opt-row">
      <label title={o.help ?? undefined}>{o.label}</label>
      {input}
    </div>
  );
}
