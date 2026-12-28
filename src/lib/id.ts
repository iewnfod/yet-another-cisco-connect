/** A new profile's id, made in the interface so that a screen can open it right after saving. */
export function newProfileId(): string {
  return typeof crypto.randomUUID === "function" ? crypto.randomUUID() : "";
}
