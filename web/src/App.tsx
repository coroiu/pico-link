import { CompanionApp } from "./app/CompanionApp";
import { DevPage } from "./dev/DevPage";

// The app's real entry point is `CompanionApp`. `?dev` keeps the debug scaffold (`FakeTransport` / raw readout)
// reachable, per the FERN DESIGN note that dev/prod share one app distinguished by a query string.
function isDevMode(): boolean {
  return typeof window !== "undefined" && new URLSearchParams(window.location.search).has("dev");
}

function App() {
  return isDevMode() ? <DevPage /> : <CompanionApp />;
}

export default App;
