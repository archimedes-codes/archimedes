import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { GlobalContextMenu } from "./components/GlobalContextMenu";
import { loadAndApplySettings } from "./lib/settings";
import { applyThemeToDocument } from "./lib/theme";
import { DEFAULT_PALETTE_ID } from "./lib/palettes";
import { useOnboarding } from "./store/onboarding";
import { useReceivedSessionRecovery } from "./hooks/useReceivedSessionRecovery";
import { useSettings } from "./store/settings";
import "./index.css";

// The app is dark by default (no flash — the CSS default is dark); the
// stored settings (theme + font) apply as soon as they arrive, and a
// "system" value subscribes the live `matchMedia` listener for the app's
// lifetime. The first frame is the DEFAULT palette's DARK reading, spelled as
// the two axes the registry now takes (`palette`, `mode`) rather than the old
// collapsed `"default-dark"` app-theme string.
applyThemeToDocument(DEFAULT_PALETTE_ID, "dark");
useOnboarding.getState().armAutoOpen();
void loadAndApplySettings((settings) => {
  useSettings.getState().setSettings(settings);
});

function ReceivedSessionRecoveryRoot() {
  useReceivedSessionRecovery();
  return null;
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ReceivedSessionRecoveryRoot />
    <App />
    <GlobalContextMenu />
  </React.StrictMode>,
);
