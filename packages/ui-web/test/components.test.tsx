import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  Button,
  Card,
  ConfirmDialog,
  DotGrid,
  Heading,
  Icon,
  IconButton,
  Input,
  Logo,
  Modal,
  SegmentedControl,
  Select,
  Spinner,
  Switch,
  Text,
} from "../src";

describe("Button", () => {
  it("renders a soft-cornered button and defaults to type=button", () => {
    render(<Button>Connect</Button>);
    const button = screen.getByRole("button", { name: "Connect" });
    expect(button).toHaveAttribute("type", "button");
    expect(button.className).toContain("rounded-input");
    expect(button.className).toContain("text-on-accent");
  });

  it("shows the particle spinner and blocks interaction while loading", () => {
    render(<Button loading>Saving</Button>);
    const button = screen.getByRole("button", { name: "Saving" });
    expect(button).toBeDisabled();
    expect(button).toHaveAttribute("aria-busy", "true");
    expect(button.querySelector("svg")).not.toBeNull();
  });
});

describe("IconButton", () => {
  it("requires and exposes an accessible label", () => {
    render(
      <IconButton label="Add a server">
        <span aria-hidden="true">+</span>
      </IconButton>,
    );
    expect(screen.getByRole("button", { name: "Add a server" })).toBeInTheDocument();
  });
});

describe("Input", () => {
  it("associates the label and help text with the input", () => {
    render(<Input label="Server" hint="chat.acme.com" defaultValue="acme" />);
    const input = screen.getByLabelText("Server");
    expect(input).toHaveValue("acme");
    expect(input).toHaveAccessibleDescription("chat.acme.com");
  });

  it("marks the field invalid and announces the error", () => {
    render(<Input label="Server" error="Enter a valid host" />);
    expect(screen.getByLabelText("Server")).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByRole("alert")).toHaveTextContent("Enter a valid host");
  });
});

describe("Text and Heading", () => {
  it("renders the requested heading element and size", () => {
    render(<Heading level={1}>Aulora</Heading>);
    const heading = screen.getByRole("heading", { level: 1, name: "Aulora" });
    expect(heading.className).toContain("text-3xl");
  });

  it("applies tone and mono classes", () => {
    render(
      <Text as="span" tone="muted" mono>
        projects/main
      </Text>,
    );
    const text = screen.getByText("projects/main");
    expect(text.className).toContain("text-text-muted");
    expect(text.className).toContain("font-mono");
  });
});

describe("Card and DotGrid", () => {
  it("renders a hairline card at the card radius", () => {
    render(<Card>Workspace</Card>);
    const card = screen.getByText("Workspace");
    expect(card.className).toContain("rounded-card");
    expect(card.className).toContain("border-border");
  });

  it("draws the dot grid on a 16px pitch using token variables", () => {
    render(<DotGrid data-testid="grid" />);
    const grid = screen.getByTestId("grid");
    expect(grid.style.backgroundSize).toBe("16px 16px");
    expect(grid.style.backgroundImage).toContain("--aulora-grid-dot");
    expect(grid).toHaveAttribute("aria-hidden", "true");
  });
});

describe("Spinner and Logo", () => {
  it("exposes a status role with a configurable label", () => {
    render(<Spinner label="Reconnecting" size={20} />);
    expect(screen.getByRole("status", { name: "Reconnecting" })).toBeInTheDocument();
  });

  it("labels the logo only when a title is provided", () => {
    const { rerender } = render(<Logo />);
    expect(screen.queryByRole("img")).not.toBeInTheDocument();
    rerender(<Logo title="Aulora" />);
    expect(screen.getByRole("img", { name: "Aulora" })).toBeInTheDocument();
  });
});

describe("Icon", () => {
  it("renders the shared path data as a decorative filled icon", () => {
    const { container } = render(<Icon name="send" size={18} />);
    const svg = container.querySelector("svg");
    expect(svg).toHaveAttribute("aria-hidden", "true");
    expect(svg).toHaveAttribute("width", "18");
    expect(svg).toHaveAttribute("viewBox", "0 0 24 24");
    expect(svg).toHaveAttribute("fill", "currentColor");
    expect(svg?.querySelectorAll("path").length).toBe(1);
  });
});

describe("Switch", () => {
  it("exposes switch semantics and toggles", () => {
    const onChange = vi.fn();
    render(<Switch checked={false} onChange={onChange} label="Make private" />);
    const control = screen.getByRole("switch", { name: "Make private" });
    expect(control).toHaveAttribute("aria-checked", "false");
    fireEvent.click(control);
    expect(onChange).toHaveBeenCalledWith(true);
  });
});

describe("SegmentedControl", () => {
  it("marks the active option with radio semantics", () => {
    render(
      <SegmentedControl
        label="Appearance"
        value="dark"
        onChange={() => undefined}
        options={[
          { value: "light", label: "Light" },
          { value: "dark", label: "Dark" },
        ]}
      />,
    );
    expect(screen.getByRole("radio", { name: "Dark" })).toBeChecked();
    expect(screen.getByRole("radio", { name: "Light" })).not.toBeChecked();
  });

  it("gives every segment an equal, non-wrapping width", () => {
    render(
      <SegmentedControl
        label="How people join"
        value="anyone"
        onChange={() => undefined}
        options={[
          { value: "anyone", label: "Anyone" },
          { value: "invite", label: "Invite only" },
        ]}
      />,
    );
    const group = screen.getByRole("group", { name: "How people join" });
    expect(group.className).toContain("grid-flow-col");
    expect(group.className).toContain("auto-cols-fr");
    for (const label of ["Anyone", "Invite only"]) {
      expect(screen.getByText(label).closest("label")?.className).toContain("whitespace-nowrap");
    }
  });
});

describe("Select", () => {
  it("opens a listbox and reports the chosen value", () => {
    const onChange = vi.fn();
    render(
      <Select
        label="Timeout"
        value="a"
        onChange={onChange}
        options={[
          { value: "a", label: "60s" },
          { value: "b", label: "5m" },
        ]}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /Timeout/ }));
    fireEvent.click(screen.getByRole("option", { name: "5m" }));
    expect(onChange).toHaveBeenCalledWith("b");
    // Choosing an item closes the listbox; focus belongs back on the trigger.
    expect(screen.getByRole("button", { name: /Timeout/ })).toHaveFocus();
  });

  it("returns focus to the trigger when the listbox closes with Escape", () => {
    render(
      <Select
        value="a"
        onChange={() => undefined}
        options={[
          { value: "a", label: "60s" },
          { value: "b", label: "5m" },
        ]}
      />,
    );
    const trigger = screen.getByRole("button", { name: /60s/ });
    fireEvent.click(trigger);
    const listbox = screen.getByRole("listbox");
    fireEvent.keyDown(listbox, { key: "Escape" });
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
  });

  it("returns focus to the trigger after a keyboard selection", () => {
    render(
      <Select
        value="a"
        onChange={() => undefined}
        options={[
          { value: "a", label: "60s" },
          { value: "b", label: "5m" },
        ]}
      />,
    );
    const trigger = screen.getByRole("button", { name: /60s/ });
    fireEvent.click(trigger);
    const listbox = screen.getByRole("listbox");
    fireEvent.keyDown(listbox, { key: "ArrowDown" });
    fireEvent.keyDown(listbox, { key: "Enter" });
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
  });

  it("indents nested options and exposes the full label as a title", () => {
    render(
      <Select
        value="a"
        onChange={() => undefined}
        options={[
          { value: "a", label: "Ideas" },
          { value: "b", label: "Nested", indent: 1, title: "Ideas / Nested" },
        ]}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /Ideas/ }));
    const nested = screen.getByRole("option", { name: "Nested" });
    expect(nested).toHaveStyle({ paddingLeft: "20px" });
    expect(nested).toHaveAttribute("title", "Ideas / Nested");
  });

  it("runs the pinned action item and closes", () => {
    const onSelect = vi.fn();
    render(
      <Select
        value="a"
        onChange={() => undefined}
        options={[{ value: "a", label: "No folder" }]}
        action={{ label: "New folder…", onSelect }}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /No folder/ }));
    fireEvent.click(screen.getByRole("option", { name: "New folder…" }));
    expect(onSelect).toHaveBeenCalled();
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
  });

  it("reaches the action item with the keyboard", () => {
    const onSelect = vi.fn();
    render(
      <Select
        value="a"
        onChange={() => undefined}
        options={[{ value: "a", label: "No folder" }]}
        action={{ label: "New folder…", onSelect }}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /No folder/ }));
    const listbox = screen.getByRole("listbox");
    fireEvent.keyDown(listbox, { key: "ArrowDown" });
    fireEvent.keyDown(listbox, { key: "Enter" });
    expect(onSelect).toHaveBeenCalled();
  });
});

describe("Modal", () => {
  it("renders a labelled dialog and closes on Escape", async () => {
    const onClose = vi.fn();
    const { rerender } = render(
      <Modal open onClose={onClose} label="Create a channel" title="Create a channel">
        <p>Body</p>
      </Modal>,
    );
    expect(screen.getByRole("dialog", { name: "Create a channel" })).toBeInTheDocument();
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    expect(onClose).toHaveBeenCalled();
    // Closing keeps the element mounted through its exit transition.
    rerender(
      <Modal open={false} onClose={onClose} label="Create a channel" title="Create a channel">
        <p>Body</p>
      </Modal>,
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("can hide the close control and the header", () => {
    render(
      <Modal open onClose={() => undefined} label="Incoming call" hideHeader hideClose>
        <p>Body</p>
      </Modal>,
    );
    expect(screen.getByRole("dialog", { name: "Incoming call" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Close" })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading")).not.toBeInTheDocument();
  });

  it("keeps destructive emphasis on the confirmation button", () => {
    render(
      <ConfirmDialog
        open
        onClose={() => undefined}
        onConfirm={() => undefined}
        title="Delete message"
        description="This cannot be undone."
        confirmLabel="Delete"
        variant="danger"
      />,
    );
    expect(screen.getByText("This cannot be undone.").className).toContain("text-[14px]");
    expect(
      screen.getByRole("dialog", { name: "Delete message" }).querySelector("header span"),
    ).toBeNull();
    expect(screen.getByRole("button", { name: "Delete" }).className.split(" ")).toContain(
      "bg-danger",
    );
  });
});

it("keeps the enclosing Modal open when Select handles Escape", () => {
  const onClose = vi.fn();
  render(
    <Modal open onClose={onClose} label="Edit">
      <Select
        label="Timeout"
        value="a"
        options={[
          { value: "a", label: "60s" },
          { value: "b", label: "5m" },
        ]}
        onChange={vi.fn()}
      />
    </Modal>,
  );
  const trigger = screen.getByRole("button", { name: "Timeout 60s" });
  expect(trigger.className).toContain("focus-visible:ring-accent");
  fireEvent.click(trigger);
  const listbox = screen.getByRole("listbox");
  expect(listbox).toHaveAttribute(
    "aria-activedescendant",
    screen.getByRole("option", { name: "60s" }).id,
  );
  fireEvent.keyDown(listbox, { key: "ArrowDown" });
  expect(listbox).toHaveAttribute(
    "aria-activedescendant",
    screen.getByRole("option", { name: "5m" }).id,
  );
  fireEvent.keyDown(listbox, { key: "Escape" });
  expect(onClose).not.toHaveBeenCalled();
  expect(screen.getByRole("dialog")).toBeInTheDocument();
  expect(screen.queryByRole("listbox")).toBeNull();
  expect(trigger).toHaveFocus();
});
it("closes Select when focus leaves its root", () => {
  render(
    <>
      <Select value="a" options={[{ value: "a", label: "60s" }]} onChange={vi.fn()} />
      <button type="button">Outside</button>
    </>,
  );
  fireEvent.click(screen.getByRole("button", { name: "60s" }));
  fireEvent.blur(screen.getByRole("listbox"), {
    relatedTarget: screen.getByRole("button", { name: "Outside" }),
  });
  expect(screen.queryByRole("listbox")).toBeNull();
});
