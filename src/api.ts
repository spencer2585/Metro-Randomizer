// Typed wrappers around the Rust commands (see src-tauri/src/main.rs).
import { invoke } from "@tauri-apps/api/core";

export interface RomInfo { label: string; verified: boolean; rando_ready: boolean; note: string | null }
export interface GameEntry {
  id: string;
  name: string;
  platform: string;
  core: string;
  colors: [string, string];
  rom_exts: string[];
  rom: RomInfo | null;
  core_installed: boolean;
  ready: boolean;
}
export interface RomCheck { ok: boolean; label: string; verified: boolean; rando_ready: boolean; message: string }
export interface CoreProgress { core: string; downloaded: number; total: number | null }

export interface LoadedGame { id: string; name: string; core: string }
/** One physical input: a key (KeyboardEvent.code), a controller button, or a stick direction. */
export type Input = { key: string } | { pad: string } | { axis: string; dir: number };
export type Profile = Record<string, Input[]>;
export interface DeviceRef { name: string; uuid: string }
export interface Settings {
  version: number;
  background_input: boolean;
  controller_mode: "standard" | "compat" | "nodinput";
  controls: { consoles: Record<string, Profile>; games: Record<string, Profile> };
  controllers: { consoles: Record<string, DeviceRef>; games: Record<string, DeviceRef> };
  hotkeys: Record<string, Input[][]>;
  fast_forward: { speed: number };
}
export interface ControlsInfo { consoles: [string, string[]][]; hotkeys: string[] }
export interface PadReport { mode: string; mappings: number; devices: { name: string; guid: string; layout: boolean; open: boolean }[]; errors: string[]; slow: string[] }
export interface PadState { index: number; name: string; uuid: string; buttons: string[]; axes: [string, number][] }

export interface GameProgress { id: string; name: string; checked: number; locations: number; pending: number; goal: boolean }
export type Notice =
  | { kind: "sent"; item: string; from: string; to: string }
  | { kind: "received"; item: string; from: string; to: string }
  | { kind: "goal"; game: string }
  | { kind: "run_complete" }
  | { kind: "door"; from: string; to: string; door: string }
  | { kind: "spawn_unlocked"; game: string; name: string }
  | { kind: "teleport"; game: string; name: string };
export interface EmuStatus {
  games: LoadedGame[];
  active: string | null;
  paused: boolean;
  fps: number;
  audio_ms: number;
  slow_count: number;
  slow_last: string | null;
  audio_ok: boolean;
  /** Per-game run progress; empty for a plain test play. */
  progress: GameProgress[];
  run_complete: boolean;
  /** Door-shuffled run: games change only through doors; no save states. */
  doors: boolean;
  /** Door runs: a game being played to its first door in the background. */
  preparing: string | null;
  fast_forward: boolean;
  fast_forward_speed: number;
  /** The game's preferred controller isn't connected (any controller works meanwhile). */
  controller_missing: string | null;
  /** The run being played (its id), if any. */
  run: string | null;
  /** Recent session messages as [sequence number, message]. */
  notices: [number, Notice][];
  /** Games running as their own program (Ship of Harkinian) and their connection. */
  external: ExternalStatus[];
  /** The external game on screen instead of an emulated one. */
  shown_external: string | null;
  /** Door runs: a teleport waiting for ordinary play: [game, room]. */
  teleport: [string, string] | null;
}
export interface ExternalStatus {
  id: string;
  name: string;
  connected: boolean;
  /** In a save of this run, items flowing. */
  playing: boolean;
  message: string;
  warning?: string;
}
export interface RegionInfo { start: number; len: number; name: string }

export interface OptionChoice { id: string; label: string }
/** A game option from its game.json; the backend resolves and validates it again. */
export type GameOption = { id: string; label: string; help?: string; affects: "rom" | "opening"; doors_only?: boolean } & (
  | { type: "choice"; choices: OptionChoice[]; random?: boolean; default: string }
  | { type: "number"; min: number; max: number; step: number; unit?: string; default: number }
  | { type: "bool"; default: boolean; text?: string }
);
export interface PresetInfo { game: string; id: string; name: string; options: GameOption[]; options_note?: string | null }
export interface RunGame { id: string; name: string; preset: string; logic_sha1: string; rom_label: string; slot_name?: string; options?: Record<string, string | number | boolean> | null }
export interface RunInfo {
  format: number;
  id: string;
  name: string;
  created: number;
  last_played: number | null;
  seed: number;
  generator_version: string;
  player_name: string;
  games: RunGame[];
  locations: number;
  /** Warnings worked out when listed (e.g. made with older game data). */
  notes?: string[];
  settings?: { doors?: boolean; start_game?: string | null; start_random?: boolean };
}
export interface MapPort { id: string; label: string; known: boolean; /** Can be gone through with what you have (logic). */ open: boolean | null }
export interface MapRoom {
  id: string;
  game: string;
  name: string;
  ports: MapPort[];
  /** Item locations here: unchecked and in logic / unchecked and not yet / checked. */
  counts: { logic: number; locked: number; checked: number };
  has_map: boolean;
}
export type LocStatus = "checked" | "logic" | "locked";
export interface RoomView {
  game: string;
  name: string;
  maps: { map: string; img: string; size: [number, number]; crop: [number, number, number, number] | null }[];
  pins: { map: string; x: number; y: number; label: string; locations: { name: string; status: LocStatus }[] }[];
  unpinned: { name: string; status: LocStatus }[];
}
export interface MapData {
  rooms: MapRoom[];
  links: { a: string; b: string }[];
  /** Rooms joined without a shuffled door: walked across, or an unshuffled door/stairs/hole. */
  paths: { a: string; b: string; kind: "walk" | "fixed" }[];
  current: string | null;
  positions: Record<string, [number, number]>;
  games: Record<string, string>;
  /** Spawn rooms been to: they can be teleported to. */
  spawns: { game: string; spawn: string; name: string; room: string }[];
}
export interface DoorLink { from_game: string; from: string; to_game: string; to: string }
export interface Placement {
  game: string; // whose location
  location: string;
  item_game: string; // whose item
  item: string;
  progression: boolean;
}
export interface Spoiler {
  games: string[];
  seed: number;
  attempts: number;
  placements: Placement[];
  playthrough: Placement[][];
  doors: DoorLink[];
  /** Warp songs and owls pointed at a door end ("outside": inside it; "inside": in front of it). */
  oneways: (DoorLink & { side: "outside" | "inside" })[];
  start_game?: string;
}

/** Runs made before cross-game support stored [location, item] pairs. */
function normalizeSpoiler(raw: any, run: RunInfo): Spoiler {
  const game = run.games[0]?.id ?? "";
  const fix = (p: any): Placement =>
    Array.isArray(p) ? { game, location: p[0], item_game: game, item: p[1], progression: false } : p;
  return {
    games: raw.games ?? [game],
    seed: raw.seed,
    attempts: raw.attempts,
    placements: (raw.placements ?? []).map(fix),
    playthrough: (raw.playthrough ?? []).map((s: any[]) => s.map(fix)),
    doors: raw.doors ?? [],
    oneways: raw.oneways ?? [],
    start_game: raw.start_game,
  };
}

export const api = {
  libraryList: () => invoke<GameEntry[]>("library_list"),
  libraryDataDir: () => invoke<string>("library_data_dir"),
  checkRom: (id: string, path: string) => invoke<RomCheck>("library_check_rom", { id, path }),
  installRom: (id: string, path: string) => invoke<RomCheck>("library_install_rom", { id, path }),
  installCore: (id: string) => invoke<void>("library_install_core", { id }),
  libraryArt: (id: string) => invoke<string | null>("library_art", { id }),
  removeGame: (id: string) => invoke<void>("library_remove", { id }),

  playStart: (id: string) => invoke<void>("play_start", { id }),
  playStop: () => invoke<void>("play_stop"),

  getFrame: (since: number) => invoke<ArrayBuffer>("get_frame", { since }),
  setKeys: (keys: string[], focused: boolean) => invoke<void>("set_keys", { keys, focused }),
  /** Options open over the game: no game input or hotkeys. */
  setInputBlocked: (blocked: boolean) => invoke<void>("set_input_blocked", { blocked }),
  setFullscreen: (on: boolean) => invoke<void>("set_fullscreen", { on }),
  /** External games (SoH) whose settings this run changed from the ones new runs start with. */
  runChangedSettings: (id: string) => invoke<string[]>("run_changed_settings", { id }),
  runKeepSettings: (id: string, asDefault: boolean) => invoke<void>("run_keep_settings", { id, asDefault }),
  /** Ship of Harkinian setup: download the Metro build (returns soh.exe), check for / make its game data. */
  sohDownload: (id: string) => invoke<string>("soh_download", { id }),
  sohNeedsGameData: (exe: string) => invoke<boolean>("soh_needs_game_data", { exe }),
  sohExtract: (exe: string, rom: string) => invoke<void>("soh_extract", { exe, rom }),
  settingsGet: () => invoke<Settings>("settings_get"),
  settingsSet: (settings: Settings) => invoke<Settings>("settings_set", { settings }),
  settingsDefaults: () => invoke<Settings>("settings_defaults"),
  controlsInfo: () => invoke<ControlsInfo>("controls_info"),
  inputDevices: () => invoke<PadState[]>("input_devices"),
  inputError: () => invoke<string | null>("input_error"),
  inputReport: () => invoke<PadReport | null>("input_report"),
  status: () => invoke<EmuStatus>("get_status"),
  switchGame: (id: string) => invoke<void>("switch_game", { id }),
  setPaused: (paused: boolean) => invoke<void>("set_paused", { paused }),
  reset: () => invoke<void>("reset_game"),
  saveState: (slot: number) => invoke<void>("save_state", { slot }),
  loadState: (slot: number) => invoke<void>("load_state", { slot }),
  readMemory: (addr: number, len: number) => invoke<number[]>("read_memory", { addr, len }),
  writeMemory: (addr: number, bytes: number[]) => invoke<void>("write_memory", { addr, bytes }),
  memoryRegions: () => invoke<RegionInfo[]>("memory_regions"),

  presetsList: () => invoke<PresetInfo[]>("presets_list"),
  runsList: () => invoke<RunInfo[]>("runs_list"),
  runCreate: (req: { games: { id: string; preset: string; options?: Record<string, string | number | boolean> }[]; name?: string; seed?: number; doors?: boolean; start?: string }) =>
    invoke<RunInfo>("run_create", { req }),
  runSpoiler: (run: RunInfo) => invoke<any>("run_spoiler", { id: run.id }).then((raw) => normalizeSpoiler(raw, run)),
  runMap: (id: string) => invoke<MapData>("run_map", { id }),
  runMapSave: (id: string, positions: Record<string, [number, number]>) => invoke<void>("run_map_save", { id, positions }),
  /** Teleport to a spawn room once you're free to move; no arguments cancels it. */
  teleport: (game?: string, spawn?: string) => invoke<void>("teleport", { game: game ?? null, spawn: spawn ?? null }),
  openMapWindow: () => invoke<void>("open_map_window"),
  runRoom: (id: string, room: string) => invoke<RoomView>("run_room", { id, room }),
  trackerImage: (id: string, game: string, img: string) => invoke<ArrayBuffer>("tracker_image", { id, game, img }),
  runDelete: (id: string) => invoke<void>("run_delete", { id }),
  runPlay: (id: string) => invoke<void>("run_play", { id }),
  /** Start a run's PC-port game again; false if it was already running. */
  runLaunchExternal: (id: string, game: string) => invoke<boolean>("run_launch_external", { id, game }),
  /** Put an external game (Ship of Harkinian) on screen, or null for the emulator. */
  showExternal: (id: string | null) => invoke<void>("show_external", { id }),
  /** Where the external game's window goes, in physical pixels; null hides it. */
  embedFocus: (focus: boolean) => invoke<void>("embed_focus", { focus }),
  embedPlace: (rect: { x: number; y: number; width: number; height: number } | null) =>
    invoke<boolean>("embed_place", { rect }),
};

export const errText = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));
