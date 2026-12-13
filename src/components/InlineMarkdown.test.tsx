import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { InlineMarkdown } from "./InlineMarkdown";

describe("InlineMarkdown", () => {
  it("renders plain text verbatim with no extra markup", () => {
    const { container } = render(<InlineMarkdown text="Which color?" />);
    expect(container.textContent).toBe("Which color?");
    expect(container.querySelector("code, strong, em, br")).toBeNull();
  });

  it("renders backtick spans as inline code pills and ignores asterisks inside them", () => {
    const { container } = render(
      <InlineMarkdown text="Narrow `on.push.branches` to `[main]`, drop `feature/*`" />,
    );
    const codes = [...container.querySelectorAll("code")].map(
      (el) => el.textContent,
    );
    expect(codes).toEqual(["on.push.branches", "[main]", "feature/*"]);
    expect(container.querySelector("em")).toBeNull();
    expect(container.textContent).toBe(
      "Narrow on.push.branches to [main], drop feature/*",
    );
  });

  it("renders **bold** and *italic* without mangling snake_case or spaced asterisks", () => {
    const { container } = render(
      <InlineMarkdown text="**Write the report:** keep head_ref_name and 2 * 3, *not* `raw_code`" />,
    );
    expect(container.querySelector("strong")?.textContent).toBe(
      "Write the report:",
    );
    expect(container.querySelector("em")?.textContent).toBe("not");
    expect(container.querySelector("code")?.textContent).toBe("raw_code");
    expect(container.textContent).toContain("head_ref_name and 2 * 3");
  });

  it("renders inline code nested inside **bold**", () => {
    const { container } = render(
      <InlineMarkdown text="Prefer **`merge_group`** here" />,
    );
    const strong = container.querySelector("strong");
    expect(strong).toBeTruthy();
    expect(strong?.querySelector("code")?.textContent).toBe("merge_group");
  });

  it("preserves unmatched backticks or asterisks as literal text", () => {
    render(<InlineMarkdown text="Unclosed `code and **bold and *star" />);
    expect(
      screen.getByText("Unclosed `code and **bold and *star"),
    ).toBeTruthy();
  });

  it("renders line breaks as <br> only when preserveLineBreaks is enabled", () => {
    const { container, rerender } = render(
      <InlineMarkdown text={"Line one\nLine two"} />,
    );
    expect(container.querySelectorAll("br")).toHaveLength(0);

    rerender(<InlineMarkdown text={"Line one\nLine two"} preserveLineBreaks />);
    expect(container.querySelectorAll("br")).toHaveLength(1);
    expect(container.textContent).toBe("Line oneLine two");
  });
});
