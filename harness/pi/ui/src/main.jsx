import { Component, StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App, { WorkspaceRecovery } from "./App.jsx";
import "./styles.css";

// A tab can outlive the hashed UI files embedded in a previous daemon.
class WorkspaceBoundary extends Component {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  render() { return this.state.failed ? <WorkspaceRecovery /> : this.props.children; }
}

createRoot(document.getElementById("root")).render(
  <StrictMode>
    <WorkspaceBoundary><App /></WorkspaceBoundary>
  </StrictMode>,
);
