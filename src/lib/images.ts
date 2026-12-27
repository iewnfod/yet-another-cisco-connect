import { convertFileSrc } from "@tauri-apps/api/core";

/** URL usable in `<img src>` and CSS for an image the app stored. */
export function assetUrl(directory: string, name?: string): string | null {
  if (!directory || !name) return null;
  return convertFileSrc(`${directory}/${name}`);
}
