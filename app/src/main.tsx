import React from "react";
import ReactDOM from "react-dom/client";
import "@fontsource-variable/onest";
import "@fontsource-variable/jetbrains-mono";
import "./styles/index.css";
import {initializeWorkspace} from "./lib/storage";
import {applyDesk} from "./components/Desk";
import { App } from "./App";

async function mount() {
  await initializeWorkspace();
  applyDesk();
  ReactDOM.createRoot(document.getElementById("root")!).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  );
}
void mount();
