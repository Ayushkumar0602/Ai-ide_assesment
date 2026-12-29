import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./styles.css";
import { RecruiterConsole } from "./App";

const rootEl = document.getElementById("root");
if (rootEl) {
  createRoot(rootEl).render(
    <StrictMode>
      <RecruiterConsole assessmentState="DRAFT" />
    </StrictMode>,
  );
}
