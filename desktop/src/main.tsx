import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App, ErrorBoundary, Problem } from "./App";
import { api } from "./lib/api";
import { AppProvider } from "./lib/state";
import "./index.css";

// The browser's own menu (reload, print, save as) has no place in an app
document.addEventListener("contextmenu", (e) => {
  if (!(e.target instanceof HTMLInputElement)) e.preventDefault();
});

const root = createRoot(document.getElementById("root")!);
api.snapshot().then(
  (snapshot) =>
    root.render(
      <StrictMode>
        <ErrorBoundary>
          <AppProvider snapshot={snapshot}>
            <App />
          </AppProvider>
        </ErrorBoundary>
      </StrictMode>,
    ),
  () => root.render(<Problem text="The search engine did not respond." />),
);
