import { expect, test } from "@playwright/test";

test.describe("Settings save flow", () => {
  test("previews dry-run changes, saves global settings, and persists across reload", async ({ page }) => {
    await page.goto("/#settings/advanced");

    const ownerInput = page.getByRole("textbox", { name: "사용자 이름" });
    await expect(ownerInput).toHaveValue("E2E Owner");

    await ownerInput.fill("E2E Saved User");
    await expect(page.getByText("저장하지 않은 변경이 있어요")).toBeVisible();

    const dryRunRes = page.waitForResponse((res) => res.url().endsWith("/api/config") && res.request().method() === "POST");
    await page.getByRole("button", { name: "변경 확인 후 저장" }).click();
    expect((await dryRunRes).status()).toBe(200);

    await expect(page.getByText("이 1개 항목을 바꿀까요?")).toBeVisible();
    await expect(page.locator("table").getByText("E2E Saved User")).toBeVisible();

    const saveRes = page.waitForResponse((res) => res.url().endsWith("/api/config") && res.request().method() === "POST");
    await page.getByRole("button", { name: "저장", exact: true }).click();
    expect((await saveRes).status()).toBe(200);

    await expect(page.getByText(/1개 항목을 저장했어요/)).toBeVisible();

    await page.reload();
    await expect(page.getByRole("textbox", { name: "사용자 이름" })).toHaveValue("E2E Saved User");
  });
});
