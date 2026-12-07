/**
 * 手机端通用样式片段。只带 `mobile:` 前缀，宽度 ≥ 768 时不生效，PC 与平板表现不变。
 */

/** 居中弹窗在手机上改为底部抽屉：贴底、占满宽度、顶部圆角、最高 90dvh、内部滚动、让出底部安全区 */
export const sheetOnMobile =
  "mobile:top-auto mobile:bottom-0 mobile:left-0 mobile:right-0 mobile:w-full mobile:max-w-none mobile:translate-x-0 mobile:translate-y-0 mobile:rounded-t-[20px] mobile:rounded-b-none mobile:border-x-0 mobile:border-b-0 mobile:max-h-[90dvh] mobile:overflow-y-auto mobile:pb-[max(1.25rem,env(safe-area-inset-bottom))] mobile:animate-sheet-up";

/** 抽屉内的底部按钮行：手机上按钮等分占满一行、高 48px */
export const sheetActionsOnMobile = "mobile:[&>*]:h-12 mobile:[&>*]:flex-1 mobile:[&>*]:text-base";
