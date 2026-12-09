import { expect, test } from "@playwright/test";

test.describe("Project chat SSE streaming flow", () => {
  test("creates a conversation, streams assistant output over SSE, and persists messages", async ({ page }) => {
    await page.goto("/#projects/demo/chat");

    await expect(page.getByRole("heading", { name: "새 대화" })).toBeVisible();
    const input = page.getByLabel("메시지");
    await input.fill("스트리밍 테스트 메시지");

    const streamReq = page.waitForResponse((res) => res.url().includes("/api/chat/stream") && res.status() === 200);
    await page.getByRole("button", { name: "보내기" }).click();

    await expect(page).toHaveURL(/#projects\/demo\/chat\/c[0-9a-f]+$/);
    await expect(page.locator("[data-md]", { hasText: "스트리밍 테스트 메시지" })).toBeVisible();
    await streamReq;

    const fullReply = "E2E 스트림 응답 시작: 실시간 SSE 전송이 정상 동작합니다.";
    await expect(page.locator("[data-md]", { hasText: fullReply })).toBeVisible({ timeout: 15_000 });
    await expect(input).toBeEnabled({ timeout: 15_000 });

    await page.reload();
    await expect(page.locator("[data-md]", { hasText: "스트리밍 테스트 메시지" })).toBeVisible();
    await expect(page.locator("[data-md]", { hasText: fullReply })).toBeVisible();
  });
});
