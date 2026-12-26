/** The variables that a build of the web app reads. */
interface ImportMetaEnv {
  /** Hides the dialogs for pairing and sharing when the value is `false`. */
  readonly VITE_SYNCHRONIZATION?: string;
  /** Replaces the relay list, for development. Contains addresses with commas between them. */
  readonly VITE_RELAY_URLS?: string;
}
