import { createRef } from "react";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { Inspector, InspectorNavigation } from "./Inspector";

describe("Conversation panels", () => {
  it("offers only Artifacts in a direct chat and keeps its slot available when open", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    const slot = createRef<HTMLDivElement>();
    const props = { library: null, projectTools: false, onSelect, artifactSlotRef: slot };
    const view = render(<Inspector {...props} section={null} collapsed />);
    const navigation = screen.getByRole("group", { name: "Lateral direita" });
    expect(within(navigation).getAllByRole("button").map(button => button.getAttribute("aria-label"))).toEqual(["Artefatos"]);
    expect(slot.current).toBeNull();

    await user.click(within(navigation).getByRole("button", { name: "Artefatos" }));
    expect(onSelect).toHaveBeenCalledExactlyOnceWith("artifacts");
    view.rerender(<Inspector {...props} section="artifacts" collapsed={false} />);
    expect(slot.current).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Artefatos" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.queryByLabelText("Contexto da conversa")).not.toBeInTheDocument();
  });

  it("keeps the file and repository panels available in a project chat", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    render(<InspectorNavigation section="github" collapsed={false} projectTools onSelect={onSelect} />);
    expect(screen.getByRole("button", { name: "GitHub" })).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("button", { name: "Artefatos" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Explorer" }));
    expect(onSelect).toHaveBeenCalledExactlyOnceWith("explorer");
    expect(screen.queryByRole("button", { name: "Inspector" })).not.toBeInTheDocument();
  });
});
