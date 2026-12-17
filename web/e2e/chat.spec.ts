import { expect, test } from "@playwright/test";

test.describe("Project chat SSE streaming flow", () => {
  test("opens the main project timeline, streams assistant output over SSE, and persists messages", async ({ page }) => {
    await page.goto("/#projects/demo/chat");

    await expect(page.getByRole("heading", { level: 2, name: "Demo Project" })).toBeVisible();
    const input = page.getByLabel("메시지");
    await input.fill("스트리밍 테스트 메시지");

    const streamReq = page.waitForResponse((res) => res.url().includes("/api/chat/stream") && res.status() === 200);
    await page.getByRole("button", { name: "보내기" }).click();

    await expect(page).toHaveURL(/#projects\/demo\/chat$/);
    await expect(page.locator("[data-md]", { hasText: "스트리밍 테스트 메시지" })).toBeVisible();
    await streamReq;

    const fullReply = "E2E 스트림 응답 시작: 실시간 SSE 전송이 정상 동작합니다.";
    await expect(page.locator("[data-md]", { hasText: fullReply })).toBeVisible({ timeout: 15_000 });
    await expect(input).toBeEnabled({ timeout: 15_000 });

    await page.reload();
    await expect(page.locator("[data-md]", { hasText: "스트리밍 테스트 메시지" })).toBeVisible();
    await expect(page.locator("[data-md]", { hasText: fullReply })).toBeVisible();
  });

  test("renders HTML and SVG artifacts in isolated iframes with code toggle, modal viewer, and 5MB fallback", async ({ page }) => {
    await page.goto("/#projects/demo/chat/c1111111111111111");

    const cards = page.locator("[data-html-artifact-card]");
    await expect(cards).toHaveCount(3);

    const htmlCard = cards.filter({ hasText: "index.html" });
    const svgCard = cards.filter({ hasText: "diagram.svg" });
    const hugeCard = cards.filter({ hasText: "huge.html" });

    // Inline HTML preview runs inside sandbox="allow-scripts" without allow-same-origin.
    await htmlCard.scrollIntoViewIfNeeded();
    const htmlIframe = htmlCard.locator("iframe");
    await expect(htmlIframe).toBeVisible();
    await expect(htmlIframe).toHaveAttribute("sandbox", "allow-scripts");
    await expect(htmlIframe).toHaveAttribute("referrerpolicy", "no-referrer");

    const htmlFrame = htmlCard.frameLocator("iframe");
    await expect(htmlFrame.getByRole("heading", { name: "인포그래픽 리포트" })).toBeVisible();
    await expect(htmlFrame.locator("#script-status")).toHaveText("스크립트 실행 완료");
    await expect(htmlFrame.locator("#isolation-status")).toHaveText("격리 확인");

    // SVG artifact renders inline too.
    await svgCard.scrollIntoViewIfNeeded();
    await expect(svgCard.locator("iframe")).toHaveAttribute("sandbox", "allow-scripts");
    await expect(svgCard.frameLocator("iframe").getByText("SVG 다이어그램")).toBeVisible();

    // Direct /api/chat/file request keeps attachment + octet-stream + nosniff security headers.
    const downloadHref = await htmlCard.getByRole("link", { name: "다운로드" }).getAttribute("href");
    if (!downloadHref) throw new Error("missing download href");
    const directRes = await page.request.get(downloadHref);
    expect(directRes.status()).toBe(200);
    expect(directRes.headers()["content-type"]).toBe("application/octet-stream");
    expect(directRes.headers()["content-disposition"]).toMatch(/^attachment;/);
    expect(directRes.headers()["x-content-type-options"]).toBe("nosniff");

    // Code toggle switches between source code and iframe preview.
    await htmlCard.getByRole("button", { name: "코드 보기" }).click();
    await expect(htmlCard.locator("iframe")).toHaveCount(0);
    await expect(htmlCard.locator("pre code")).toContainText("인포그래픽 리포트");
    await htmlCard.getByRole("button", { name: "미리보기" }).click();
    await expect(htmlCard.locator("iframe")).toBeVisible();

    // Refresh button re-renders cleanly.
    await htmlCard.getByRole("button", { name: "새로고침" }).click();
    await expect(htmlFrame.getByRole("heading", { name: "인포그래픽 리포트" })).toBeVisible();

    // Fullscreen modal opens, renders isolated iframe, supports code view, and closes on Esc.
    await htmlCard.getByRole("button", { name: "크게 보기" }).click();
    const dialog = page.locator('dialog[open][aria-label="index.html 아티팩트 보기"]');
    await expect(dialog).toBeVisible();
    await expect(dialog.locator("iframe")).toHaveAttribute("sandbox", "allow-scripts");
    await expect(dialog.frameLocator("iframe").getByRole("heading", { name: "인포그래픽 리포트" })).toBeVisible();
    await dialog.getByRole("button", { name: "코드 보기" }).click();
    await expect(dialog.locator("pre code")).toContainText("인포그래픽 리포트");
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);

    // Oversized (>5MB) artifact skips auto-rendering and offers download.
    await hugeCard.scrollIntoViewIfNeeded();
    await expect(hugeCard.locator("[data-artifact-oversized]")).toBeVisible();
    await expect(hugeCard.locator("iframe")).toHaveCount(0);
    await expect(hugeCard.getByRole("link", { name: "다운로드" }).first()).toBeVisible();

    // Regular file still renders as a normal file link.
    await expect(page.getByRole("link", { name: /notes\.txt/ })).toBeVisible();
  });
});
