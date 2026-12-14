import { render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { DevPage } from "./DevPage";

describe("DevPage", () => {
  it("renders the debug meter and connects the fake transport", async () => {
    render(<DevPage />);
    expect(screen.getByTestId("meter-canvas")).toBeInTheDocument();
    await waitFor(() => expect(screen.getByTestId("info-line")).toHaveTextContent("telemetry proto"));
  });
});
