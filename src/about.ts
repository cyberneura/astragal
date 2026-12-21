import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { openUrl } from "@tauri-apps/plugin-opener";
import { builtLine } from "./built";

interface AppInfo {
  name: string;
  version: string;
  /** Build date and time (Unix seconds, UTC). Shown in local time */
  built_at: number;
  /** Time zone abbreviation at that time (tzdata's tm_zone). null on Windows */
  zone: string | null;
  description: string;
  repository_url: string;
  vendor_name: string;
  vendor_url: string;
}

/**
 * window.open cannot be used, for the same reason as in links.ts (WKWebView returns null).
 * Hand the URL to the default browser instead.
 */
function bindExternalLink(anchor: HTMLAnchorElement, url: string): void {
  anchor.href = url;
  anchor.title = url;
  anchor.addEventListener("click", (event) => {
    event.preventDefault();
    openUrl(url).catch((error: unknown) => {
      console.error(`astragal: could not open ${url}`, error);
    });
  });
}

function render(info: AppInfo): void {
  document.getElementById("about-name")!.textContent = info.name;
  document.getElementById("about-version")!.textContent = `Version ${info.version}`;
  document.getElementById("about-description")!.textContent = info.description;
  bindExternalLink(
    document.getElementById("about-repository") as HTMLAnchorElement,
    info.repository_url,
  );
  const vendor = document.getElementById("about-vendor") as HTMLAnchorElement;
  vendor.textContent = info.vendor_name;
  bindExternalLink(vendor, info.vendor_url);
  document.getElementById("about-copyright")!.textContent =
    `© ${new Date().getFullYear()} ${info.vendor_name}`;
  // Fill this in last, so the other fields are shown even if the date cannot be (if Intl throws)
  try {
    document.getElementById("about-build-date")!.textContent = builtLine(
      new Date(info.built_at * 1000),
      info.zone,
    );
  } catch (e) {
    console.error("astragal: could not show the build time", e);
  }
}

window.addEventListener("load", async () => {
  try {
    render(await invoke<AppInfo>("app_info"));
  } catch (e) {
    console.error("astragal: failed to load app info", e);
  }
  // Ask for the window to be shown only after the DOM is filled (so the white initial background is not seen).
  // Do not use requestAnimationFrame. WebKit stops frames on hidden pages, so waiting for a paint
  // while waiting to be shown never finishes.
  invoke("about_window_ready").catch((e: unknown) => {
    console.error("astragal: failed to show the about window", e);
  });

  // Cmd+W is handled by Close Window in the default app menu, so it is not needed. Only Esc is handled here.
  window.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      event.preventDefault();
      void getCurrentWebviewWindow().close();
    }
  });
});
