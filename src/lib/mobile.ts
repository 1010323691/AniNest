/**
 * 手机端通用样式片段。只带 `max-md:` 前缀，宽度 ≥ 768 时不生效，PC 与平板表现不变。
 */

/** 居中弹窗在手机上改为底部抽屉：贴底、占满宽度、顶部圆角、最高 90dvh、内部滚动、让出底部安全区 */
export const sheetOnMobile =
  "max-md:top-auto max-md:bottom-0 max-md:left-0 max-md:right-0 max-md:w-full max-md:max-w-none max-md:translate-x-0 max-md:translate-y-0 max-md:rounded-t-[20px] max-md:rounded-b-none max-md:border-x-0 max-md:border-b-0 max-md:max-h-[90dvh] max-md:overflow-y-auto max-md:pb-[max(1.25rem,env(safe-area-inset-bottom))] max-md:animate-sheet-up";

/** 抽屉内的底部按钮行：手机上按钮等分占满一行、高 48px */
export const sheetActionsOnMobile = "max-md:[&>*]:h-12 max-md:[&>*]:flex-1 max-md:[&>*]:text-base";
