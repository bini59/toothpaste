import { expect, test } from "@playwright/test";

test.describe("Board approve and drop flows", () => {
  test("approves a reviewed PR and drops an in-progress ticket with persistence", async ({ page }) => {
    await page.goto("/#board");

    const demo1Card = page.locator(".ui-card", { hasText: "DEMO-1" });
    await expect(demo1Card).toBeVisible();

    await demo1Card.getByRole("button", { name: "staging 머지 승인" }).click();
    const approveRes = page.waitForResponse((res) => res.url().endsWith("/api/approve") && res.request().method() === "POST");
    await demo1Card.getByRole("button", { name: "머지 승인", exact: true }).click();
    expect((await approveRes).status()).toBe(200);

    await expect(demo1Card.getByText("staging 머지 중")).toBeVisible();
    await expect(demo1Card.getByRole("button", { name: "취소", exact: true })).toBeVisible();

    const demo2Card = page.locator(".ui-card", { hasText: "DEMO-2" });
    await expect(demo2Card).toBeVisible();

    await demo2Card.getByRole("button", { name: "그만두기" }).click();
    const dropRes = page.waitForResponse((res) => res.url().endsWith("/api/drop") && res.request().method() === "POST");
    await demo2Card.getByRole("button", { name: "그만두기", exact: true }).click();
    expect((await dropRes).status()).toBe(200);

    await expect(page.locator(".ui-card", { hasText: "DEMO-2" })).toHaveCount(0);

    await page.reload();
    const reloadedDemo1 = page.locator(".ui-card", { hasText: "DEMO-1" });
    await expect(reloadedDemo1.getByText("staging 머지 중")).toBeVisible();
    await expect(reloadedDemo1.getByRole("button", { name: "취소", exact: true })).toBeVisible();
    await expect(page.locator(".ui-card", { hasText: "DEMO-2" })).toHaveCount(0);
  });
});
