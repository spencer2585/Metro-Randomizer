import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { forceCollide, forceLink, forceManyBody, forceSimulation, forceX, forceY, SimulationNodeDatum } from "d3-force";
import { api, errText, LocStatus, MapData, MapRoom, RoomView as RoomViewData } from "../api";

// The run map: rooms you've been in, each listing every shuffled door in it.
// Doors you've been through are wired to where they lead; the rest say "???".
// Rooms you walked between (or joined by a door that isn't shuffled) get a grey
// line; save & quit, death, Fly and the like only move "you are here".
// Each room shows its item locations: green = can get now (logic), red = not
// yet; doors you can't get through yet are red. Click a room's title for its
// real map (from the game's PopTracker pack). Drag rooms to arrange them (kept
// per run), drag the background to pan, scroll to zoom.

const HEAD = 28; // room title height
const ROW = 22; // door row height
const MIN_W = 200;
const MAX_W = 480;
const GAP = 28; // space kept between rooms

type Pos = Record<string, [number, number]>;

const roomH = (r: MapRoom) => (r.ports.length ? HEAD + r.ports.length * ROW + 6 : HEAD);

// Text widths, to size rooms so names fit.
let measureCtx: CanvasRenderingContext2D | null = null;
function textW(text: string, font: string): number {
  if (!measureCtx) measureCtx = document.createElement("canvas").getContext("2d");
  if (!measureCtx) return text.length * 7;
  measureCtx.font = `${font} ${getComputedStyle(document.body).fontFamily || "sans-serif"}`;
  return measureCtx.measureText(text).width;
}

function badgeText(r: MapRoom): string {
  const { logic, locked, checked } = r.counts;
  return logic + locked === 0 ? (checked > 0 ? "✓" : "") : `${logic} ${locked}`;
}

/** Push overlapping rooms apart (rectangles, with a gap). `fixed` rooms don't move. */
function separate(pos: Pos, size: Map<string, [number, number]>, fixed: Set<string>): Pos {
  const out: Pos = { ...pos };
  const ids = Object.keys(out).filter((id) => size.has(id));
  for (let iter = 0; iter < 80; iter++) {
    let moved = false;
    for (let i = 0; i < ids.length; i++) {
      for (let j = i + 1; j < ids.length; j++) {
        const a = ids[i],
          b = ids[j];
        const [aw, ah] = size.get(a)!,
          [bw, bh] = size.get(b)!;
        const dx = out[b][0] - out[a][0],
          dy = out[b][1] - out[a][1];
        const ox = (aw + bw) / 2 + GAP - Math.abs(dx),
          oy = (ah + bh) / 2 + GAP - Math.abs(dy);
        if (ox <= 0 || oy <= 0) continue;
        moved = true;
        // Out along the axis that needs the least moving.
        const [mx, my] = ox < oy ? [(dx >= 0 ? 1 : -1) * ox, 0] : [0, (dy >= 0 ? 1 : -1) * oy];
        const fa = fixed.has(a),
          fb = fixed.has(b);
        if (fa && fb) continue;
        const sa = fa ? 0 : fb ? 1 : 0.5,
          sb = fb ? 0 : fa ? 1 : 0.5;
        out[a] = [out[a][0] - mx * sa, out[a][1] - my * sa];
        out[b] = [out[b][0] + mx * sb, out[b][1] + my * sb];
      }
    }
    if (!moved) break;
  }
  for (const id of ids) out[id] = [Math.round(out[id][0]), Math.round(out[id][1])];
  return out;
}

/** "Pewter Pokemon Center Entrance" in "Pewter City" -> "Pokemon Center". */
function shortLabel(label: string, room: string): string {
  let s = label.replace(/\b(Entrance|Exit)\b/g, "").replace(/\s+/g, " ").trim();
  for (const pre of [room, room.replace(/ (City|Town)$/, "")]) {
    if (s.startsWith(pre + " ") && s.length > pre.length + 3) return s.slice(pre.length + 1);
  }
  return s || label;
}

/** Place rooms that have no position yet, near rooms they connect to; rooms with positions stay put. */
function layout(data: MapData, known: Pos, widths: Map<string, number>): Pos {
  const roomOfPort = new Map<string, string>();
  data.rooms.forEach((r) => r.ports.forEach((p) => roomOfPort.set(p.id, r.id)));
  const pairs = [
    ...data.links.map((l) => [roomOfPort.get(l.a), roomOfPort.get(l.b)] as const),
    ...data.paths.map((p) => [p.a, p.b] as const),
  ].filter(([a, b]) => a && b && a !== b) as [string, string][];
  const missing = data.rooms.filter((r) => !known[r.id]);
  if (missing.length === 0) return known;

  type N = SimulationNodeDatum & { id: string; h: number; w: number };
  const nodes: N[] = data.rooms.map((r) => {
    const p = known[r.id];
    const n: N = { id: r.id, h: roomH(r), w: widths.get(r.id) ?? MIN_W };
    if (p) {
      n.fx = p[0];
      n.fy = p[1];
    } else {
      // Start next to a placed neighbour if there is one.
      const nb = pairs.find(([a, b]) => (a === r.id && known[b]) || (b === r.id && known[a]));
      const q = nb ? known[nb[0] === r.id ? nb[1] : nb[0]] : null;
      n.x = (q ? q[0] : 0) + (Math.random() - 0.5) * 300;
      n.y = (q ? q[1] : 0) + (Math.random() - 0.5) * 300;
    }
    return n;
  });
  const sim = forceSimulation(nodes)
    .force("link", forceLink(pairs.map(([source, target]) => ({ source, target }))).id((d: any) => d.id).distance(300).strength(0.5))
    .force("charge", forceManyBody().strength(-500))
    .force("x", forceX(0).strength(0.04))
    .force("y", forceY(0).strength(0.04))
    .force("collide", forceCollide<N>().radius((d) => Math.max(d.w, d.h) / 2 + 30))
    .stop();
  for (let i = 0; i < 300; i++) sim.tick();
  const out: Pos = { ...known };
  nodes.forEach((n) => (out[n.id] = [Math.round(n.x!), Math.round(n.y!)]));
  return out;
}

export default function MapView({ runId, live, compact }: { runId: string; live?: boolean; compact?: boolean }) {
  const [data, setData] = useState<MapData | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [pos, setPos] = useState<Pos>({});
  const [view, setView] = useState({ x: 0, y: 0, k: compact ? 0.7 : 0.85 });
  const [colors, setColors] = useState<Record<string, [string, string]>>({});
  const [hover, setHover] = useState<string | null>(null);
  const svgRef = useRef<SVGSVGElement>(null);
  const drag = useRef<{ kind: "pan" | "room"; id?: string; sx: number; sy: number; ox: number; oy: number } | null>(null);
  const posRef = useRef(pos);
  posRef.current = pos;
  const centered = useRef<string | null>(null);
  const [openRoom, setOpenRoom] = useState<string | null>(null);
  // Teleports (live only): the menu, the one waiting for ordinary play, the last error.
  const [tpMenu, setTpMenu] = useState(false);
  const [tpWaiting, setTpWaiting] = useState<[string, string] | null>(null);
  const [tpError, setTpError] = useState<string | null>(null);
  // Route to the open room, while it's asked for: recomputed as the map changes (you move).
  const [routing, setRouting] = useState(false);
  const route = useMemo(
    () => (routing && openRoom && data?.current ? (openRoom === data.current ? [] : findRoute(data, data.current, openRoom)) : undefined),
    [routing, openRoom, data],
  );
  const onRoute = useMemo(() => new Set((route ?? []).map((s) => s.key)), [route]);

  useEffect(() => {
    api.libraryList().then((gs) => setColors(Object.fromEntries(gs.map((g) => [g.id, g.colors]))), () => {});
  }, []);

  // Load, and keep up with the run while it's played.
  useEffect(() => {
    let stop = false;
    let busy = false;
    const load = () => {
      // Not while the window is minimized or hidden, and one request at a time.
      if (busy || document.visibilityState === "hidden") return;
      busy = true;
      api
        .runMap(runId)
        .then(
          (d) => {
            if (stop) return;
            setError(null);
            setData((old) => (old && JSON.stringify(old) === JSON.stringify(d) ? old : d));
          },
          (e) => !stop && setError(errText(e)),
        )
        .finally(() => (busy = false));
    };
    load();
    const t = live ? setInterval(load, 1000) : undefined;
    return () => {
      stop = true;
      if (t) clearInterval(t);
    };
  }, [runId, live]);

  useEffect(() => {
    if (!live) return;
    const poll = () => api.status().then((s) => setTpWaiting(s.run === runId ? s.teleport : null), () => {});
    poll();
    const t = setInterval(poll, 500);
    return () => clearInterval(t);
  }, [runId, live]);

  const teleport = (game?: string, spawn?: string) => {
    setTpMenu(false);
    setTpError(null);
    api.teleport(game, spawn).then(
      () => api.status().then((s) => setTpWaiting(s.teleport), () => {}),
      (e) => setTpError(errText(e)),
    );
  };

  // Each room wide enough for its title and its doors (label + where it goes).
  const widths = useMemo(() => {
    const m = new Map<string, number>();
    if (!data) return m;
    const byPort = new Map<string, MapRoom>();
    data.rooms.forEach((r) => r.ports.forEach((p) => byPort.set(p.id, r)));
    const otherEnd = new Map<string, string>();
    data.links.forEach((l) => {
      otherEnd.set(l.a, l.b);
      otherEnd.set(l.b, l.a);
    });
    for (const r of data.rooms) {
      let w = textW((r.id === data.current ? "● " : "") + r.name, "bold 13px") + 24 + textW(badgeText(r), "bold 12px") + 28;
      for (const p of r.ports) {
        const to = otherEnd.get(p.id);
        const dest = to ? byPort.get(to) : undefined;
        const destText = dest ? (dest.game !== r.game ? `${data.games[dest.game] ?? dest.game} · ${dest.name}` : dest.name) : "???";
        w = Math.max(w, textW(shortLabel(p.label, r.name), "12px") + textW(destText, "600 11.5px") + 40);
      }
      m.set(r.id, Math.ceil(Math.min(MAX_W, Math.max(MIN_W, w))));
    }
    return m;
  }, [data]);
  const sizes = useMemo(() => {
    const m = new Map<string, [number, number]>();
    data?.rooms.forEach((r) => m.set(r.id, [widths.get(r.id) ?? MIN_W, roomH(r)]));
    return m;
  }, [data, widths]);

  // Lay out rooms that are new, then make sure nothing overlaps (rooms grow as
  // doors get known); positions are saved so every view of the map agrees.
  useEffect(() => {
    if (!data) return;
    const base = { ...data.positions, ...posRef.current };
    const placed = layout(data, base, widths);
    const next = separate(placed, sizes, new Set());
    const changed = data.rooms.some((r) => !base[r.id] || base[r.id][0] !== next[r.id][0] || base[r.id][1] !== next[r.id][1]);
    if (changed || Object.keys(posRef.current).length === 0) {
      setPos(next);
      if (changed) api.runMapSave(runId, next).catch(() => {});
    }
  }, [data, runId, widths, sizes]);

  const centerOn = useCallback(
    (id: string | null | undefined) => {
      const p = id && posRef.current[id];
      const svg = svgRef.current;
      if (!p || !svg) return;
      const { width, height } = svg.getBoundingClientRect();
      setView((v) => ({ ...v, x: width / 2 - p[0] * v.k, y: height / 2 - p[1] * v.k }));
    },
    [],
  );

  // Follow the player: re-centre when they arrive somewhere new.
  useEffect(() => {
    if (data?.current && pos[data.current] && centered.current !== data.current) {
      centered.current = data.current;
      centerOn(data.current);
    }
  }, [data?.current, pos, centerOn]);

  const roomOfPort = useMemo(() => {
    const m = new Map<string, MapRoom>();
    data?.rooms.forEach((r) => r.ports.forEach((p) => m.set(p.id, r)));
    return m;
  }, [data]);
  const other = useMemo(() => {
    const m = new Map<string, string>();
    data?.links.forEach((l) => {
      m.set(l.a, l.b);
      m.set(l.b, l.a);
    });
    return m;
  }, [data]);

  const portXY = (portId: string, towardX: number): [number, number] | null => {
    const r = roomOfPort.get(portId);
    const p = r && pos[r.id];
    if (!r || !p) return null;
    const i = r.ports.findIndex((q) => q.id === portId);
    const top = p[1] - roomH(r) / 2;
    const y = top + HEAD + i * ROW + ROW / 2;
    const w = widths.get(r.id) ?? MIN_W;
    return [towardX >= p[0] ? p[0] + w / 2 : p[0] - w / 2, y];
  };

  const onDown = (e: React.PointerEvent, roomId?: string) => {
    e.stopPropagation();
    (e.target as Element).setPointerCapture?.(e.pointerId);
    if (roomId) {
      const p = pos[roomId];
      drag.current = { kind: "room", id: roomId, sx: e.clientX, sy: e.clientY, ox: p[0], oy: p[1] };
    } else {
      drag.current = { kind: "pan", sx: e.clientX, sy: e.clientY, ox: view.x, oy: view.y };
    }
  };
  const onMove = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d) return;
    const dx = e.clientX - d.sx,
      dy = e.clientY - d.sy;
    if (d.kind === "pan") setView((v) => ({ ...v, x: d.ox + dx, y: d.oy + dy }));
    else setPos((p) => ({ ...p, [d.id!]: [d.ox + dx / view.k, d.oy + dy / view.k] }));
  };
  const onUp = (e: React.PointerEvent) => {
    const d = drag.current;
    drag.current = null;
    if (d?.kind !== "room") return;
    if (Math.abs(e.clientX - d.sx) + Math.abs(e.clientY - d.sy) < 4) {
      setOpenRoom(d.id!); // a click, not a drag
      return;
    }
    // Dropped on top of other rooms: move them out of the way, not the dropped one.
    const next = separate(posRef.current, sizes, new Set([d.id!]));
    setPos(next);
    api.runMapSave(runId, next).catch(() => {});
  };
  const onWheel = (e: React.WheelEvent) => {
    const rect = svgRef.current!.getBoundingClientRect();
    const mx = e.clientX - rect.left,
      my = e.clientY - rect.top;
    setView((v) => {
      const k = Math.min(2.5, Math.max(0.15, v.k * Math.exp(-e.deltaY * 0.0015)));
      return { k, x: mx - ((mx - v.x) * k) / v.k, y: my - ((my - v.y) * k) / v.k };
    });
  };

  const color = (g: string) => colors[g]?.[0] ?? "#4cafef";
  const gameName = (g: string) => data?.games[g] ?? g;

  if (error) return <div className="map-empty">Couldn't load the map: {error}</div>;
  if (!data) return <div className="map-empty">Loading map…</div>;

  const spawnRooms = new Set(data.spawns.map((sp) => sp.room));
  const explored = data.rooms.reduce((n, r) => n + r.ports.filter((p) => p.known).length, 0);
  const total = data.rooms.reduce((n, r) => n + r.ports.length, 0);

  return (
    <div className={"map" + (compact ? " compact" : "")}>
      <div className="map-tools">
        <span className="dim">
          {data.rooms.length} rooms · {explored}/{total} doors in them explored
        </span>
        <span className="map-key">
          <i className="line walk" /> walked
        </span>
        <span className="map-key">
          <i className="line fixed" /> unshuffled door
        </span>
        <div className="spacer" />
        {Object.keys(data.games).map((g) => (
          <span key={g} className="map-key">
            <i style={{ background: color(g) }} /> {gameName(g)}
          </span>
        ))}
        <button className="ghost" onClick={() => centerOn(data.current)} disabled={!data.current}>
          ⌖ Where am I
        </button>
        {live && (
          <div className="tp">
            {tpWaiting ? (
              <span className="tp-wait">
                Teleporting to {tpWaiting[1]} ({tpWaiting[0]}) when you're free to move…{" "}
                <button className="ghost" onClick={() => teleport()}>
                  Cancel
                </button>
              </span>
            ) : (
              <button
                className={"ghost" + (tpMenu ? " on" : "")}
                onClick={() => setTpMenu((m) => !m)}
                disabled={data.spawns.length === 0}
                title="Back to a spawn room you've been to (for when you're stuck)"
              >
                ⤴ Teleport
              </button>
            )}
            {tpMenu && (
              <div className="tp-menu">
                {Object.keys(data.games).map((g) =>
                  data.spawns
                    .filter((sp) => sp.game === g)
                    .map((sp) => (
                      <button key={g + sp.spawn} onClick={() => teleport(sp.game, sp.spawn)}>
                        <i style={{ background: color(g) }} /> {gameName(g)} · {sp.name}
                      </button>
                    )),
                )}
                <div className="dim tp-note">Happens once you're walking around (not in a menu, battle or door).</div>
              </div>
            )}
            {tpError && <span className="tp-error">{tpError}</span>}
          </div>
        )}
      </div>
      {data.rooms.length === 0 ? (
        <div className="map-empty">Nothing yet: the map fills in as you move around.</div>
      ) : (
        <svg
          ref={svgRef}
          className="map-svg"
          onPointerDown={(e) => onDown(e)}
          onPointerMove={onMove}
          onPointerUp={onUp}
          onWheel={onWheel}
        >
          <g transform={`translate(${view.x},${view.y}) scale(${view.k})`}>
            {/* Walking / unshuffled connections, room to room */}
            {data.paths.map((p) => {
              const ra = data.rooms.find((r) => r.id === p.a),
                rb = data.rooms.find((r) => r.id === p.b);
              const pa = pos[p.a],
                pb = pos[p.b];
              if (!ra || !rb || !pa || !pb) return null;
              const a = edgePoint(pa, widths.get(ra.id) ?? MIN_W, roomH(ra), pb);
              const b = edgePoint(pb, widths.get(rb.id) ?? MIN_W, roomH(rb), pa);
              return (
                <line
                  key={p.a + ">" + p.b}
                  x1={a[0]}
                  y1={a[1]}
                  x2={b[0]}
                  y2={b[1]}
                  className={"map-path " + p.kind + (onRoute.has(p.a + ">" + p.b) ? " route" : "")}
                >
                  <title>{p.kind === "walk" ? "Walked between these" : "Door/stairs that isn't shuffled"}</title>
                </line>
              );
            })}
            {/* Door connections */}
            {data.links.map((l) => {
              const ra = roomOfPort.get(l.a),
                rb = roomOfPort.get(l.b);
              const pa = ra && pos[ra.id],
                pb = rb && pos[rb.id];
              if (!pa || !pb) return null;
              const same = ra === rb;
              const a = portXY(l.a, same ? Infinity : pb[0]);
              const b = portXY(l.b, same ? Infinity : pa[0]);
              if (!a || !b) return null;
              const bend = (x: number, p: [number, number]) => (x > p[0] ? 1 : -1) * Math.max(60, Math.abs(a[0] - b[0]) * 0.35);
              const d = `M${a[0]},${a[1]} C${a[0] + bend(a[0], pa)},${a[1]} ${b[0] + bend(b[0], pb)},${b[1]} ${b[0]},${b[1]}`;
              const hot = hover === l.a || hover === l.b;
              const cross = ra.game !== rb.game;
              return (
                <path
                  key={l.a}
                  d={d}
                  className={"map-link" + (cross ? " cross" : "") + (hot ? " hot" : "") + (onRoute.has(l.a) ? " route" : "")}
                  stroke={cross ? undefined : color(ra.game)}
                />
              );
            })}
            {/* Rooms */}
            {data.rooms.map((r) => {
              const p = pos[r.id];
              if (!p) return null;
              const h = roomH(r);
              const W = widths.get(r.id) ?? MIN_W;
              const x = p[0] - W / 2,
                y = p[1] - h / 2;
              const here = r.id === data.current;
              const { logic, locked, checked } = r.counts;
              return (
                <g key={r.id} transform={`translate(${x},${y})`} className={"map-room" + (here ? " here" : "")}>
                  <rect width={W} height={h} rx={8} className="map-room-box" style={{ stroke: here ? undefined : color(r.game) }} />
                  <rect width={W} height={HEAD} rx={8} className="map-room-head" style={{ fill: color(r.game) }} onPointerDown={(e) => onDown(e, r.id)} />
                  {r.ports.length > 0 && (
                    <rect y={HEAD - 8} width={W} height={8} style={{ fill: color(r.game) }} onPointerDown={(e) => onDown(e, r.id)} />
                  )}
                  <text x={10} y={18} className="map-room-title" onPointerDown={(e) => onDown(e, r.id)}>
                    {here ? "● " : ""}
                    {spawnRooms.has(r.id) ? "⤴ " : ""}
                    {r.name}
                    <title>{`${r.name}: click for its map${r.has_map ? "" : " (none: item list only)"}, drag to move`}</title>
                  </text>
                  <RoomCounts x={W - 8} logic={logic} locked={locked} checked={checked} onDown={(e) => onDown(e, r.id)} />
                  {r.ports.map((port, i) => {
                    const to = other.get(port.id);
                    const dest = to ? roomOfPort.get(to) : undefined;
                    const cy = HEAD + i * ROW + ROW / 2 + 2;
                    const label = shortLabel(port.label, r.name);
                    const destText = dest ? (dest.game !== r.game ? `${gameName(dest.game)} · ${dest.name}` : dest.name) : "???";
                    return (
                      <g
                        key={port.id}
                        className={"map-port" + (port.known ? " known" : "") + (port.open === false ? " shut" : "")}
                        onPointerEnter={() => setHover(port.id)}
                        onPointerLeave={() => setHover((h) => (h === port.id ? null : h))}
                        onDoubleClick={() => dest && centerOn(dest.id)}
                      >
                        <title>{`${port.label}\n→ ${dest ? `${gameName(dest.game)}: ${dest.name}` : "not been through yet"}${port.open === false ? "\nCan't get through yet (logic)" : ""}`}</title>
                        <rect x={2} y={HEAD + i * ROW + 2} width={W - 4} height={ROW} className="map-port-bg" />
                        <text x={10} y={cy + 4} className="map-port-name">
                          {label}
                        </text>
                        <text x={W - 10} y={cy + 4} textAnchor="end" className="map-port-dest">
                          {destText}
                        </text>
                      </g>
                    );
                  })}
                </g>
              );
            })}
          </g>
        </svg>
      )}
      {openRoom && (
        <RoomPanel
          runId={runId}
          roomId={openRoom}
          live={live}
          onClose={() => (setOpenRoom(null), setRouting(false))}
          routing={routing}
          onToggleRoute={() => setRouting((r) => !r)}
          route={route}
          hasCurrent={!!data.current}
          spawns={live ? data.spawns.filter((sp) => sp.room === openRoom) : []}
          onTeleport={(sp) => teleport(sp.game, sp.spawn)}
          roomName={(id) => {
            const r = data.rooms.find((x) => x.id === id);
            if (!r) return id.split("|")[1];
            return Object.keys(data.games).length > 1 && r.game !== data.rooms.find((x) => x.id === data.current)?.game
              ? `${gameName(r.game)} · ${r.name}`
              : r.name;
          }}
        />
      )}
    </div>
  );
}

/** Green (can get now) and red (not yet) location counts in a room's title bar; ✓ when all done. */
function RoomCounts({ x, logic, locked, checked, onDown }: { x: number; logic: number; locked: number; checked: number; onDown: (e: React.PointerEvent) => void }) {
  if (logic + locked === 0) {
    return checked > 0 ? (
      <text x={x} y={19} textAnchor="end" className="map-count done" onPointerDown={onDown}>
        ✓<title>{`All ${checked} checked`}</title>
      </text>
    ) : null;
  }
  const items: [number, string, string][] = [];
  if (locked) items.push([locked, "locked", `${locked} you can't get yet`]);
  if (logic) items.push([logic, "logic", `${logic} you can get now`]);
  let right = x;
  return (
    <g onPointerDown={onDown}>
      {items.map(([n, cls, tip]) => {
        const w = textW(String(n), "bold 12px") + 12;
        right -= w + 4;
        return (
          <g key={cls} transform={`translate(${right + 4},6)`}>
            <rect width={w} height={16} rx={8} className={"map-count-bg " + cls} />
            <text x={w / 2} y={12} textAnchor="middle" className="map-count">
              {n}
            </text>
            <title>{tip + (checked ? `, ${checked} checked` : "")}</title>
          </g>
        );
      })}
    </g>
  );
}

// Tracker pack images, loaded once (object URLs).
const imageCache = new Map<string, Promise<string>>();
function trackerImage(runId: string, game: string, img: string): Promise<string> {
  const key = `${runId}|${game}|${img}`;
  let p = imageCache.get(key);
  if (!p) {
    p = api.trackerImage(runId, game, img).then((buf) => URL.createObjectURL(new Blob([buf], { type: /\.jpe?g$/i.test(img) ? "image/jpeg" : "image/png" })));
    imageCache.set(key, p);
  }
  return p;
}

function pinStatus(locs: { status: LocStatus }[]): "done" | "logic" | "mixed" | "locked" {
  const open = locs.filter((l) => l.status !== "checked");
  if (open.length === 0) return "done";
  const logic = open.filter((l) => l.status === "logic").length;
  return logic === open.length ? "logic" : logic > 0 ? "mixed" : "locked";
}

const STATUS_TEXT: Record<LocStatus, string> = { checked: "checked", logic: "can get now", locked: "can't get yet" };

/** A room's real map(s) with a pin per item location, over the run map. */
function RoomPanel({
  runId,
  roomId,
  live,
  onClose,
  routing,
  onToggleRoute,
  route,
  hasCurrent,
  roomName,
  spawns,
  onTeleport,
}: {
  runId: string;
  roomId: string;
  live?: boolean;
  onClose: () => void;
  routing: boolean;
  onToggleRoute: () => void;
  route: RouteStep[] | null | undefined;
  hasCurrent: boolean;
  roomName: (id: string) => string;
  spawns: MapData["spawns"];
  onTeleport: (sp: MapData["spawns"][number]) => void;
}) {
  const [view, setView] = useState<RoomViewData | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [picked, setPicked] = useState<number | null>(null);
  useEffect(() => {
    let stop = false;
    let busy = false;
    const load = () => {
      if (busy || document.visibilityState === "hidden") return;
      busy = true;
      api
        .runRoom(runId, roomId)
        .then(
          (v) => {
            if (stop) return;
            setError(null);
            // Same as before: keep the old object, so nothing re-renders.
            setView((old) => (old && JSON.stringify(old) === JSON.stringify(v) ? old : v));
          },
          (e) => !stop && setError(errText(e)),
        )
        .finally(() => (busy = false));
    };
    load();
    const t = live ? setInterval(load, 2000) : undefined;
    return () => {
      stop = true;
      if (t) clearInterval(t);
    };
  }, [runId, roomId, live]);

  // A location can have more than one pin (e.g. two doors into the same cave).
  const all = view ? [...new Map([...view.pins.flatMap((p) => p.locations), ...view.unpinned].map((l) => [l.name, l])).values()] : [];
  const n = (s: LocStatus) => all.filter((l) => l.status === s).length;
  const pin = picked !== null && view ? view.pins[picked] : null;
  return (
    <div className="room-panel" onPointerDown={(e) => e.stopPropagation()} onWheel={(e) => e.stopPropagation()}>
      <div className="room-panel-head">
        <b>{view?.name ?? roomId.split("|")[1]}</b>
        {view && (
          <span className="dim">
            <span className="tag-logic">{n("logic")} can get now</span> · <span className="tag-locked">{n("locked")} not yet</span> · {n("checked")} checked
          </span>
        )}
        <div className="spacer" />
        {spawns.map((sp) => (
          <button key={sp.spawn} className="ghost" onClick={() => onTeleport(sp)} title="Teleport here once you're free to move">
            ⤴ Teleport here
          </button>
        ))}
        <button
          className={"ghost" + (routing ? " on" : "")}
          onClick={onToggleRoute}
          disabled={!hasCurrent}
          title={hasCurrent ? "The doors to take from where you are to here" : "Go through a door first: the map doesn't know where you are yet"}
        >
          ➜ Route here
        </button>
        <button className="ghost" onClick={onClose}>
          ✕
        </button>
      </div>
      {routing && (
        <div className="room-route">
          {route === null ? (
            <div className="dim">No way here on the map yet: only doors you've been through and places you've walked between count.</div>
          ) : route && route.length === 0 ? (
            <div className="dim">You're here.</div>
          ) : (
            route && (
              <ol>
                {route.map((s, i) => (
                  <li key={i} className={s.shut ? "shut" : ""}>
                    {s.kind === "door" ? (
                      <>
                        In <b>{roomName(s.from)}</b>, take <b>{s.label}</b>
                      </>
                    ) : s.kind === "walk" ? (
                      <>
                        From <b>{roomName(s.from)}</b>, walk
                      </>
                    ) : (
                      <>
                        From <b>{roomName(s.from)}</b>, take the door/stairs
                      </>
                    )}{" "}
                    → {roomName(s.to)}
                    {s.shut && <span className="dim"> (logic says you can't get through yet)</span>}
                  </li>
                ))}
              </ol>
            )
          )}
        </div>
      )}
      {error && <div className="map-empty">{error}</div>}
      {view && (
        <div className="room-panel-body">
          {view.maps.length === 0 && <div className="dim">No map for this room in the tracker pack.</div>}
          {view.maps.map((m) => (
            <TrackerMap
              key={m.map}
              runId={runId}
              game={view.game}
              m={m}
              pins={view.pins.map((p, i) => ({ ...p, i })).filter((p) => p.map === m.map)}
              picked={picked}
              onPick={setPicked}
            />
          ))}
          {pin && (
            <div className="room-panel-list">
              <b>{pin.label}</b>
              {pin.locations.map((l) => (
                <div key={l.name} className={"loc " + l.status}>
                  <i /> {l.name} <span className="dim">· {STATUS_TEXT[l.status]}</span>
                </div>
              ))}
            </div>
          )}
          {view.unpinned.length > 0 && (
            <div className="room-panel-list">
              <b>{view.maps.length ? "Not on the map" : "Locations"}</b>
              {view.unpinned.map((l) => (
                <div key={l.name} className={"loc " + l.status}>
                  <i /> {l.name} <span className="dim">· {STATUS_TEXT[l.status]}</span>
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function TrackerMap({
  runId,
  game,
  m,
  pins,
  picked,
  onPick,
}: {
  runId: string;
  game: string;
  m: RoomViewData["maps"][number];
  pins: (RoomViewData["pins"][number] & { i: number })[];
  picked: number | null;
  onPick: (i: number) => void;
}) {
  const [url, setUrl] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    trackerImage(runId, game, m.img).then(setUrl, (e) => setErr(errText(e)));
  }, [runId, game, m.img]);
  const [x0, y0, x1, y1] = m.crop ?? [0, 0, m.size[0], m.size[1]];
  const cw = x1 - x0,
    ch = y1 - y0;
  // Fit in about 640x420, but no more than 4x (pixel art stays crisp).
  const k = Math.min(640 / cw, 420 / ch, 4);
  if (err) return <div className="dim">Map image missing: {err}</div>;
  return (
    <div className="tracker-map" style={{ width: cw * k, height: ch * k }}>
      {url && <img src={url} alt="" style={{ left: -x0 * k, top: -y0 * k, width: m.size[0] * k, height: m.size[1] * k }} />}
      {pins.map((p) => {
        const st = pinStatus(p.locations);
        return (
          <button
            key={p.i}
            className={"tracker-pin " + st + (picked === p.i ? " picked" : "")}
            style={{ left: (p.x - x0) * k, top: (p.y - y0) * k }}
            onClick={() => onPick(p.i)}
            title={`${p.label}\n${p.locations.map((l) => `${l.name}: ${STATUS_TEXT[l.status]}`).join("\n")}`}
          >
            {p.locations.length > 1 ? p.locations.filter((l) => l.status !== "checked").length || "" : ""}
          </button>
        );
      })}
    </div>
  );
}

/** One step of a route: through a door (named, from the room you're in), walking, or an unshuffled door. */
interface RouteStep {
  from: string;
  to: string;
  kind: "door" | "walk" | "fixed";
  label?: string;
  /** The door's in logic says you can't get through it yet. */
  shut?: boolean;
  /** For highlighting: the link's outside port, or the path's "a>b". */
  key: string;
}

/**
 * The fewest transitions from `start` to `goal` using what's on the map: doors
 * you've been through (either way: doors are coupled), places you walked
 * between, and unshuffled doors. Doors logic says you can't get through yet are
 * only used when there's no other way (and marked). Jumps (save & quit, Fly,
 * ...) aren't routes.
 */
function findRoute(data: MapData, start: string, goal: string): RouteStep[] | null {
  const roomOfPort = new Map<string, MapRoom>();
  data.rooms.forEach((r) => r.ports.forEach((p) => roomOfPort.set(p.id, r)));
  const portOf = new Map<string, { label: string; open: boolean | null }>();
  data.rooms.forEach((r) => r.ports.forEach((p) => portOf.set(p.id, { label: shortLabel(p.label, r.name), open: p.open })));
  const edges = new Map<string, (RouteStep & { cost: number })[]>();
  const add = (e: RouteStep & { cost: number }) => {
    if (!edges.has(e.from)) edges.set(e.from, []);
    edges.get(e.from)!.push(e);
  };
  for (const l of data.links) {
    const ra = roomOfPort.get(l.a),
      rb = roomOfPort.get(l.b);
    if (!ra || !rb) continue;
    for (const [from, to, port] of [
      [ra.id, rb.id, l.a],
      [rb.id, ra.id, l.b],
    ] as const) {
      const p = portOf.get(port)!;
      const shut = p.open === false;
      add({ from, to, kind: "door", label: p.label, shut, key: l.a, cost: shut ? 1000 : 1 });
    }
  }
  for (const p of data.paths) {
    const key = p.a + ">" + p.b;
    add({ from: p.a, to: p.b, kind: p.kind, key, cost: 1 });
    add({ from: p.b, to: p.a, kind: p.kind, key, cost: 1 });
  }
  // Dijkstra (tiny graph: a plain scan is fine).
  const dist = new Map<string, number>([[start, 0]]);
  const prev = new Map<string, RouteStep>();
  const done = new Set<string>();
  while (true) {
    let cur: string | null = null;
    for (const [id, d] of dist) if (!done.has(id) && (cur === null || d < dist.get(cur)!)) cur = id;
    if (cur === null) return null;
    if (cur === goal) break;
    done.add(cur);
    for (const e of edges.get(cur) ?? []) {
      const nd = dist.get(cur)! + e.cost;
      if (nd < (dist.get(e.to) ?? Infinity)) {
        dist.set(e.to, nd);
        prev.set(e.to, e);
      }
    }
  }
  const steps: RouteStep[] = [];
  for (let at = goal; at !== start; ) {
    const e = prev.get(at)!;
    steps.unshift(e);
    at = e.from;
  }
  return steps;
}

/** Where the line from a room's centre towards `to` leaves its box. */
function edgePoint(c: [number, number], w: number, h: number, to: [number, number]): [number, number] {
  const dx = to[0] - c[0],
    dy = to[1] - c[1];
  if (dx === 0 && dy === 0) return c;
  const t = Math.min(w / 2 / Math.abs(dx || 1e-9), h / 2 / Math.abs(dy || 1e-9));
  return [c[0] + dx * t, c[1] + dy * t];
}


/** The map in its own window: follows whichever door run is being played. */
export function MapWindow() {
  const [run, setRun] = useState<string | null | undefined>(undefined);
  useEffect(() => {
    document.title = "Metro · Map";
    const poll = () => api.status().then((s) => setRun(s.doors ? s.run : null), () => setRun(null));
    poll();
    const t = setInterval(poll, 1500);
    return () => clearInterval(t);
  }, []);
  return (
    <div className="map-window">
      {run ? (
        <MapView key={run} runId={run} live />
      ) : (
        <div className="map-empty">{run === undefined ? "…" : "The map shows here while you play a run with shuffled doors."}</div>
      )}
    </div>
  );
}
