import { expect, test } from "@playwright/test";

test.describe("Release deploy flow", () => {
  test("requests and cancels a production deploy for a staged ticket", async ({ page }) => {
    await page.goto("/#release");

    const deploySection = page
      .locator("section")
      .filter({ has: page.getByRole("heading", { name: "티켓 배포", exact: true }) });
    const ticketRow = deploySection.locator("tr", { hasText: "DEMO-3" });
    await expect(ticketRow).toBeVisible();

    await ticketRow.getByRole("button", { name: "prod 반영" }).click();
    const deployRes = page.waitForResponse((res) => res.url().endsWith("/api/deploy") && res.request().method() === "POST");
    await ticketRow.getByRole("button", { name: "prod 반영", exact: true }).click();
    expect((await deployRes).status()).toBe(200);

    const liveSection = page
      .locator("section")
      .filter({ has: page.getByRole("heading", { name: "진행 중", exact: true }) });
    await expect(liveSection).toBeVisible();
    await expect(liveSection.getByText("DEMO-3")).toBeVisible();
    await expect(liveSection.getByText("요청됨", { exact: true })).toBeVisible();

    await page.reload();
    await expect(liveSection.getByText("DEMO-3")).toBeVisible();
    await expect(liveSection.getByText("요청됨", { exact: true })).toBeVisible();

    await liveSection.getByRole("button", { name: "취소", exact: true }).click();
    const cancelRes = page.waitForResponse(
      (res) => res.url().endsWith("/api/deploy-cancel") && res.request().method() === "POST",
    );
    await liveSection.getByRole("button", { name: "요청 취소", exact: true }).click();
    expect((await cancelRes).status()).toBe(200);

    await expect(liveSection).toHaveCount(0);
  });
});
