const assert = require("node:assert/strict");
const { chromium } = require("playwright");

async function check(origin) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME_PATH,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  try {
    const host = await browser.newPage({ timezoneId: "Pacific/Auckland" });
    const peer = await browser.newPage({ timezoneId: "America/Los_Angeles" });
    const route = new URL("/#lunch_poll", origin).href;
    for (const [page, name] of [[host, "Visit host"], [peer, "Visit peer"]]) {
      page.setDefaultTimeout(8000);
      await page.goto(route);
      await page.getByLabel("Your name").fill(name);
      await page.getByRole("button", { name: "Join", exact: true }).click();
      await page.getByRole("button", { name: "Join", exact: true }).waitFor({
        state: "detached",
      });
    }
    const watch = peer.getByRole("region", { name: "Recent visits" });
    await watch.waitFor({ state: "detached" });
    assert.equal(
      await peer.getByRole("button", {
        name: "Log that we went to Noodles (host)",
      })
        .count(),
      0,
    );
    await peer.getByRole("button", { name: "Neutral Noodles" }).click();
    await host.getByRole("button", { name: "Rule out Tacos" }).click();
    await host.locator('[data-option="noodles"]').getByText(
      "0 liked · 1 neutral · 0 ruled out",
    ).waitFor();
    await host.getByRole("button", {
      name: "Log that we went to Noodles (host)",
    }).click();
    await watch.getByRole("heading", { name: "Noodles", exact: true })
      .waitFor();
    await watch.getByText("0 liked · 1 neutral · 0 ruled out").waitFor();
    const date = watch.locator("[data-visit-day]");
    await watch.getByText(/^[A-Z][a-z]{2} \d+, \d{4}$/u).waitFor();
    const calendarDay = Number(await date.getAttribute("data-visit-day"));
    assert.ok(calendarDay > 0);
    const format = new Intl.DateTimeFormat("en-US", {
      dateStyle: "medium",
      timeZone: "UTC",
    });
    assert.equal(
      await date.textContent(),
      format.format(calendarDay * 86_400_000),
    );
    const hostDate = host.getByRole("region", { name: "Recent visits" })
      .locator(
        "[data-visit-day]",
      );
    assert.equal(await hostDate.textContent(), await date.textContent());
    assert.equal(await watch.getByText("Remove visit to Noodles").count(), 0);

    await peer.getByRole("button", { name: "Neutral Noodles" }).click();
    await host.locator('[data-option="noodles"]').getByText(
      "0 liked · 0 neutral · 0 ruled out",
    ).waitFor();
    await watch.getByText("0 liked · 1 neutral · 0 ruled out").waitFor();
    await peer.reload();
    await watch.getByText("0 liked · 1 neutral · 0 ruled out").waitFor();

    const history = host.getByRole("region", { name: "Recent visits" });
    const remove = history.getByText("Remove visit to Noodles", {
      exact: true,
    });
    const confirm = history.getByRole("button", { name: "Yes, remove visit" });
    await remove.click();
    await confirm.waitFor();
    await remove.click();
    await confirm.waitFor({ state: "hidden" });
    await watch.getByRole("heading", { name: "Noodles", exact: true })
      .waitFor();

    await remove.click();
    await confirm.click();
    await watch.waitFor({ state: "detached" });
  } finally {
    await browser.close();
  }
}

check(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
