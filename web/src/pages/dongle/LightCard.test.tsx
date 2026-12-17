import "@testing-library/jest-dom/vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { LightCard } from "./LightCard";

afterEach(cleanup);

describe("light legend: phone asking for access", () => {
  it("a board with phone control lists the two-flash pattern with the button instruction", () => {
    render(<LightCard hasVoice hasPhone />);
    expect(screen.getByTestId("light-card")).toHaveTextContent("Very fast blink: a phone is asking for access. Press the button to give it access.");
    expect(document.querySelector('[data-pattern="phone"]')).not.toBeNull();
  });

  it("a board without it does not", () => {
    render(<LightCard hasVoice />);
    expect(screen.getByTestId("light-card")).not.toHaveTextContent("a phone is asking for access");
  });
});
