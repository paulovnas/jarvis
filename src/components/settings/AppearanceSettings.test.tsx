import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { applyBrandAccent, DEFAULT_BRAND_ACCENT } from "@/core/brand-accent";
import { AppearanceSettings } from "./AppearanceSettings";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

afterEach(() => {
  cleanup();
  applyBrandAccent(DEFAULT_BRAND_ACCENT);
  invoke.mockReset();
});

it("starts at pear green and uses the saved accent for the sidebar logo", async () => {
  invoke.mockResolvedValue("#c7a5ee");
  const user = userEvent.setup();
  render(<AppearanceSettings />);
  expect(screen.getByRole("button", { name: "Verde-pera" })).toHaveAttribute("aria-pressed", "true");
  await user.click(screen.getByRole("button", { name: "Lilás" }));
  expect(invoke).toHaveBeenCalledWith("save_accent_color", { color: "#c7a5ee" });
  await waitFor(() => expect(screen.getByRole("button", { name: "Lilás" })).toHaveAttribute("aria-pressed", "true"));
  expect(document.documentElement.style.getPropertyValue("--mutira-dark-accent")).toBe("#c7a5ee");
});

it("applies a custom color only after it is saved and lets the user retry a failed write", async () => {
  invoke.mockRejectedValueOnce(new Error("failed")).mockResolvedValueOnce("#112233");
  const user = userEvent.setup();
  render(<AppearanceSettings />);
  fireEvent.change(screen.getByLabelText("Cor personalizada"), { target: { value: "#112233" } });
  expect(invoke).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Aplicar" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Não foi possível salvar");
  expect(screen.getByRole("button", { name: "Verde-pera" })).toHaveAttribute("aria-pressed", "true");
  await user.click(screen.getByRole("button", { name: "Aplicar" }));
  await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
  expect(screen.getByLabelText("Cor personalizada")).toHaveValue("#112233");
  expect(document.documentElement.style.getPropertyValue("--mutira-dark-accent")).not.toBe("#112233");
});
