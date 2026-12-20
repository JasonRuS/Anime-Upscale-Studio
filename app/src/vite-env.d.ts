/// <reference types="vite/client" />
declare module "lottie-web/build/player/lottie_light.js" {
  import lottie from "lottie-web";
  export default lottie;
}

declare module "ola" {
  export default function Ola<T extends Record<string, number>>(initial: T, time?: number): T & {
    set(values: Partial<T>, time?: number): void;
  };
}
