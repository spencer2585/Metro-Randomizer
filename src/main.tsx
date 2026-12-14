import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { MapWindow } from "./views/MapView";

// The pop-out map is a second window of the same page, told apart by its label.
const isMapWindow = getCurrentWindow().label === "map";
import "./styles.css";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    {isMapWindow ? <MapWindow /> : <App />}
  </React.StrictMode>,
);
