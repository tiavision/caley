declare module 'app:fonts' {
  /** Typlet's font files, the first that has a character is the one a browser takes; and its styles without them. */
  export const faces: { file: string; bold: boolean; ranges: [number, number][] }[];
  export const styles: string;
}
declare module 'wawoff2' {
  const woff2: { decompress(file: Uint8Array): Promise<Uint8Array> };
  export default woff2;
}
