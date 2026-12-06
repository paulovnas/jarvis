import { existsSync, readFileSync } from "node:fs";
import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { MutiraLogo } from "./MutiraLogo";

it("draws an accessible Mutira wordmark using the app's primary color", () => {
  render(<MutiraLogo alt="Mutira" variant="horizontal" />);
  const logo = screen.getByRole("img", { name: "Mutira" });
  expect(logo).toHaveTextContent("Mutira");
  expect(logo.querySelector(".text-primary")).toHaveAttribute("fill", "currentColor");
});

it("uses the Mutira icon in the README and omits obsolete public logos", () => {
  expect(readFileSync("README.md", "utf8")).toContain('src="public/mutira.png"');
  for (const name of ["icon", "horizontal", "vertical"]) {
    expect(existsSync(`public/logo_${name}.png`)).toBe(false);
    expect(existsSync(`public/logo_${name}_background.png`)).toBe(false);
  }
});

it("ships the new macOS icon and matching favicon", () => {
  expect(readFileSync("src-tauri/icons/icon.icns").subarray(0, 4).toString()).toBe("icns");
  expect(readFileSync("src-tauri/icons/128x128.png").equals(readFileSync("public/mutira.png"))).toBe(true);
  expect(readFileSync("index.html", "utf8")).toContain('href="/mutira.png"');
});
