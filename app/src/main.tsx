import React from "react";
import ReactDOM from "react-dom/client";
import "@fontsource-variable/onest";
import "@fontsource-variable/jetbrains-mono";
import "./styles/app.css";
import "./styles/studio.css";
import "./styles/optics.css";
import "./styles/interface.css";
import "./styles/presentation.css";
import "./styles/coast.css";
import "./styles/desk.css";
import "./styles/screening.css";
import "./styles/director.css";
import {applyDesk} from "./components/Desk";
import { App } from "./App";

applyDesk();
ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
