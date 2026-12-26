import type { ImageSummary } from "../api/types";

/** Untagged image left behind by a rebuild or a pull (`<none>:<none>`). */
export function isDangling(i: { tags: string[] }): boolean {
  return i.tags.every((t) => t === "<none>:<none>");
}

/** 12 hex chars, like `docker images`. */
export function shortImageId(id: string): string {
  return id.replace(/^sha256:/, "").slice(0, 12);
}

/** One line of the Images table: a tag, or the id of an untagged image. */
export interface ImageRow {
  key: string;
  image: ImageSummary;
  repository: string | null;
  tag: string | null;
  /** What remove / pull is called with: the tag, else the image id. */
  ref: string;
}

/** `repo:tag` → [repo, tag]; the registry port is not a tag. */
export function splitTag(ref: string): [string, string | null] {
  const i = ref.lastIndexOf(":");
  if (i <= 0 || ref.slice(i).includes("/")) return [ref, null];
  return [ref.slice(0, i), ref.slice(i + 1)];
}

/** One row per tag, like `docker images`; untagged images get one row. */
export function imageRows(images: ImageSummary[]): ImageRow[] {
  return images.flatMap((image): ImageRow[] => {
    const tags = image.tags.filter((t) => t !== "<none>:<none>");
    if (tags.length === 0) {
      return [{ key: image.id, image, repository: null, tag: null, ref: image.id }];
    }
    return tags.map((t) => {
      const [repository, tag] = splitTag(t);
      return { key: `${image.id}|${t}`, image, repository, tag, ref: t };
    });
  });
}

/**
 * The reference grammar's characters, nothing that could change an API
 * path. Same rule as `nem_core::is_valid_image_ref`.
 */
const IMAGE_REF = /^(?![/\-.:@])(?!.*\.\.)(?!.*\/\/)[A-Za-z0-9_.\-/:@]{1,512}(?<![/:@])$/;

export function isValidImageRef(s: string): boolean {
  return IMAGE_REF.test(s);
}

/** Registry a reference is pulled from. Same rule as `nem_core::registry_of`. */
export function registryOf(ref: string): string {
  const first = ref.includes("/") ? ref.slice(0, ref.indexOf("/")) : "";
  if (!/[.:A-Z]/.test(first) && first !== "localhost") return "docker.io";
  const host = first.toLowerCase();
  return ["index.docker.io", "registry-1.docker.io", "hub.docker.com"].includes(host) ? "docker.io" : host;
}

/** A typed registry (`https://GHCR.io/`) as logins name it, or null while it is not one. */
export function typedRegistry(s: string): string | null {
  const host = s.trim().replace(/^https?:\/\//, "").replace(/\/.*$/, "");
  return /[.:]/.test(host) || host === "localhost" ? registryOf(`${host}/x`) : null;
}

/** `nginx` → `nginx:latest`, as the backend does before pulling. */
export function withDefaultTag(ref: string): string {
  const last = ref.split("/").pop() ?? ref;
  return last.includes(":") || ref.includes("@") ? ref : `${ref}:latest`;
}
