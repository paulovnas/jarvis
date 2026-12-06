import { useState } from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { BotMove, BotTarget } from "@/core/bots";
import { BotsSidebar } from "./BotsSidebar";
import { defaultAppearance, type BotItem, type GroupItem } from "./types";

const aurora: BotItem = { id: "aurora", name: "Aurora", description: "", instructions: "", soul: "", memory: "", model: null, appearance: defaultAppearance, sectionId: null, conversationId: null, isDefault: false };
const jarvito: BotItem = { ...aurora, id: "jarvito", name: "Jarvito", isDefault: true };
const team: GroupItem = { id: "team", workspaceId: "workspace", name: "Equipe", path: "", icon: "", color: "", sectionId: null, adminBotId: aurora.id, memberBotIds: [aurora.id], conversationId: "team-chat" };
const botTarget: BotTarget = { kind: "bot", id: aurora.id };
const groupTarget: BotTarget = { kind: "group", id: team.id };
const sections = [{ id: "work", name: "Trabalho" }, { id: "ideas", name: "Ideias" }];
const shared = { bots: [jarvito, aurora], groups: [team], sections, selected: null, onSelect: vi.fn(), onCreate: vi.fn(), onEdit: vi.fn() };

describe("bot sidebar organization", () => {
  it("interleaves saved bots and groups while keeping Jarvito pinned", () => {
    render(<BotsSidebar {...shared} order={[groupTarget, { kind: "bot", id: jarvito.id }, botTarget]} onMove={vi.fn()} />);
    const orderedButtons = screen.getAllByRole("button", { name: /^(Jarvito|Equipe|Aurora)/ });
    expect(orderedButtons.map(button => button.textContent)).toEqual([
      "JarvitoBot principal", "Equipe1 participante · Admin Aurora", "Aurora",
    ]);
    expect(screen.queryByRole("button", { name: "Mover Jarvito" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Editar Equipe" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Editar seção Trabalho" })).not.toBeInTheDocument();
  });

  it("restores a folded section, renames it from its context menu and hides project bots", async () => {
    const user = userEvent.setup();
    const onCollapse = vi.fn().mockResolvedValue(true);
    const onEdit = vi.fn();
    const projectBot = { ...aurora, id: "writer", name: "Redator", scopeProjectId: team.id };
    const roster = { ...shared, bots: [jarvito, { ...aurora, sectionId: "work" }, projectBot], onCollapse, onEdit };
    const view = render(<BotsSidebar {...roster} sections={[{ ...sections[0], collapsed: true }]} />);
    const section = screen.getByRole("button", { name: "Trabalho" });
    expect(section).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("button", { name: "Aurora" })).not.toBeInTheDocument();
    fireEvent.contextMenu(section);
    await user.click(await screen.findByRole("menuitem", { name: "Renomear seção" }));
    expect(onEdit).toHaveBeenCalledWith("section", "work");
    await user.click(section);
    expect(onCollapse).toHaveBeenCalledWith("work", false);
    view.rerender(<BotsSidebar {...roster} sections={[{ ...sections[0], collapsed: false }]} />);
    expect(screen.getByRole("button", { name: "Aurora" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Redator" })).not.toBeInTheDocument();
  });

  it("reorders a group and moves it into and out of collapsed and empty sections by keyboard", async () => {
    const user = userEvent.setup();
    const moved = vi.fn();
    function Sidebar() {
      const [group, setGroup] = useState(team);
      const [order, setOrder] = useState([botTarget, groupTarget]);
      return <BotsSidebar {...shared} groups={[group]} order={order} onMove={async placement => {
        moved(placement);
        setGroup(current => ({ ...current, sectionId: placement.sectionId }));
        setOrder(placement.before ? [groupTarget, botTarget] : [botTarget, groupTarget]);
        return true;
      }} />;
    }
    render(<Sidebar />);
    const moveButton = () => screen.getByRole("button", { name: /^Equipe/ });
    expect(moveButton()).toHaveAccessibleDescription(/Option e Espaço/);
    await user.click(moveButton());
    expect(shared.onSelect).toHaveBeenLastCalledWith("group", "team");
    moveButton().focus();
    await user.keyboard("{Alt>} {/Alt}[ArrowUp][Enter]");
    expect(moved).toHaveBeenLastCalledWith({ target: groupTarget, sectionId: null, before: botTarget });
    expect(screen.getAllByRole("button", { name: /^(Equipe|Aurora)/ })[0]).toHaveTextContent("Equipe");

    await user.click(screen.getByRole("button", { name: "Trabalho" }));
    moveButton().focus();
    await user.keyboard("{Alt>} {/Alt}[ArrowDown][ArrowDown][Enter]");
    expect(moved).toHaveBeenLastCalledWith({ target: groupTarget, sectionId: "work", before: null });
    expect(screen.getByRole("button", { name: "Trabalho" })).toHaveAttribute("aria-expanded", "true");
    expect(moveButton()).toHaveFocus();

    await user.keyboard("{Alt>} {/Alt}[ArrowDown] ");
    expect(moved).toHaveBeenLastCalledWith({ target: groupTarget, sectionId: "ideas", before: null });
    expect(moveButton()).toHaveFocus();

    await user.keyboard("{Alt>} {/Alt}[ArrowUp][ArrowUp] ");
    expect(moved).toHaveBeenLastCalledWith({ target: groupTarget, sectionId: null, before: null });
    expect(moveButton()).toHaveFocus();

    await user.keyboard("{Alt>} {/Alt}[ArrowUp][Escape]");
    expect(moved).toHaveBeenCalledTimes(4);
    expect(moveButton()).toHaveFocus();
  });

  it("uses the hovered half of a row and a section header as pointer destinations", async () => {
    const onMove = vi.fn<(placement: BotMove) => Promise<boolean>>().mockResolvedValue(true);
    const onMoveSection = vi.fn<(id: string, beforeId: string | null) => Promise<boolean>>().mockResolvedValue(true);
    const coordinates: Record<string, [number, number]> = {
      "before:bot:aurora": [110, 130],
      "after:bot:aurora": [130, 150],
      "before:group:team": [150, 170],
      "after:group:team": [170, 190],
      "section:work": [200, 230],
      "before:section-item:work": [200, 215],
      "after:section-item:work": [215, 230],
      "before:section-item:ideas": [250, 265],
      "after:section-item:ideas": [265, 280],
    };
    const bounds = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const row = this.querySelector<HTMLElement>(":scope > [data-bot-drag-row]");
      const range = coordinates[this.dataset.botDropArea ?? (row ? `before:${row.dataset.botDragRow}` : "")];
      return range ? new DOMRect(0, range[0], 230, range[1] - range[0]) : new DOMRect(0, 0, 240, 630);
    });
    try {
      render(<BotsSidebar {...shared} order={[botTarget, groupTarget]} onMove={onMove} onMoveSection={onMoveSection} />);
      const handle = screen.getByRole("button", { name: /^Equipe/ });
      const dragTo = (row: HTMLElement, from: number, clientY: number) => {
        const pointer = { isPrimary: true, pointerId: 1, pointerType: "mouse", clientX: 32, button: 0, buttons: 1 };
        fireEvent.pointerDown(row, { ...pointer, clientY: from });
        fireEvent.pointerMove(document, { ...pointer, clientY: from - 8 });
        fireEvent.pointerMove(document, { ...pointer, clientY });
        fireEvent.pointerUp(document, { ...pointer, buttons: 0, clientY });
      };
      dragTo(handle, 170, 120);
      await waitFor(() => expect(onMove).toHaveBeenLastCalledWith({ target: groupTarget, sectionId: null, before: botTarget }));
      dragTo(handle, 170, 220);
      await waitFor(() => expect(onMove).toHaveBeenLastCalledWith({ target: groupTarget, sectionId: "work", before: null }));
      dragTo(screen.getByRole("button", { name: "Ideias" }), 266, 207);
      await waitFor(() => expect(onMoveSection).toHaveBeenCalledWith("ideas", "work"));
    } finally {
      bounds.mockRestore();
    }
  });

  it("moves custom sections from their headings without moving the pinned assistant", async () => {
    const user = userEvent.setup();
    const onMoveSection = vi.fn().mockResolvedValue(true);
    render(<BotsSidebar {...shared} onMoveSection={onMoveSection} />);
    const ideas = screen.getByRole("button", { name: "Ideias" });
    expect(ideas).toHaveAttribute("aria-keyshortcuts", "Alt+Space");
    ideas.focus();
    await user.keyboard("{Alt>} {/Alt}[ArrowUp][Enter]");
    expect(onMoveSection).toHaveBeenCalledWith("ideas", "work");
    expect(ideas).toHaveFocus();
    expect(screen.getByRole("button", { name: /^Jarvito/ })).not.toHaveAttribute("aria-keyshortcuts");
  });

  it("places the working signal on the avatar instead of duplicating the unread indicator", () => {
    render(<BotsSidebar {...shared} runningConversationIds={new Set(["team-chat"])} unreadConversationIds={new Set(["team-chat"])} />);
    const active = screen.getByRole("button", { name: /^Equipe/ });
    expect(active.querySelector('[data-bot-presence="sidebar"]')?.children).toHaveLength(3);
    expect(active.querySelector('[aria-label="Não lida"]')).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Aurora" }).querySelector("[data-bot-presence]")).toBeNull();
  });
});
