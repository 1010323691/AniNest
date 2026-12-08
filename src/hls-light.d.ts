// hls.js 的精简构建（不含字幕、多音轨、DRM）没有单独的类型声明，接口与完整版相同
declare module "hls.js/light" {
  export * from "hls.js";
  export { default } from "hls.js";
}
