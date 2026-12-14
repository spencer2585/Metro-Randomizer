import { useState } from "react";
import Library from "./views/Library";
import Runs from "./views/Runs";
import Play from "./views/Play";
import Options from "./views/Options";

type Tab = "library" | "runs" | "options";

export default function App() {
  const [tab, setTab] = useState<Tab>("library");
  const [playing, setPlaying] = useState(false);

  if (playing) return <Play onExit={() => setPlaying(false)} />;

  return (
    <div className="shell">
      <header className="topbar">
        <div className="brand">
          <span className="logo" aria-hidden>
            <i /> <i />
          </span>
          Metro
        </div>
        <nav className="tabs">
          <button className={tab === "library" ? "on" : ""} onClick={() => setTab("library")}>
            Library
          </button>
          <button className={tab === "runs" ? "on" : ""} onClick={() => setTab("runs")}>
            Runs
          </button>
          <button className={tab === "options" ? "on" : ""} onClick={() => setTab("options")}>
            Options
          </button>
        </nav>
        <div className="spacer" />
      </header>
      <main className="content">
        {tab === "library" ? (
          <Library onPlay={() => setPlaying(true)} />
        ) : tab === "runs" ? (
          <Runs onGoLibrary={() => setTab("library")} onPlay={() => setPlaying(true)} />
        ) : (
          <Options />
        )}
      </main>
    </div>
  );
}
