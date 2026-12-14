// Keyboard -> the backend. The backend maps keys and controllers to console
// buttons and hotkeys (Options tab); here we only report which keys are held
// and whether the window has focus.
import { api } from "../api";

function isTyping(e: KeyboardEvent) {
  const t = e.target as HTMLElement | null;
  return !!t && (t.tagName === "INPUT" || t.tagName === "SELECT" || t.tagName === "TEXTAREA");
}

/** Start reporting keys. Call `poll()` once per animation frame. Returns a stop function. */
export function createInput() {
  const held = new Set<string>();
  let dirty = true;
  let focused = document.hasFocus();

  const down = (e: KeyboardEvent) => {
    if (isTyping(e)) return;
    e.preventDefault(); // Tab, Space, arrows etc. belong to the game while playing
    if (!focused) {
      // A key arrived, so the window has focus (its focus event can be missed when
      // focus comes back from Ship of Harkinian).
      focused = true;
      dirty = true;
    }
    if (!held.has(e.code)) {
      held.add(e.code);
      dirty = true;
    }
  };
  const up = (e: KeyboardEvent) => {
    if (held.delete(e.code)) dirty = true;
  };
  const blur = () => {
    held.clear();
    focused = false;
    dirty = true;
  };
  const focus = () => {
    focused = true;
    dirty = true;
  };
  window.addEventListener("keydown", down);
  window.addEventListener("keyup", up);
  window.addEventListener("blur", blur);
  window.addEventListener("focus", focus);

  return {
    poll() {
      if (dirty) {
        dirty = false;
        api.setKeys([...held], focused);
      }
    },
    stop() {
      window.removeEventListener("keydown", down);
      window.removeEventListener("keyup", up);
      window.removeEventListener("blur", blur);
      window.removeEventListener("focus", focus);
      api.setKeys([], focused);
    },
  };
}
