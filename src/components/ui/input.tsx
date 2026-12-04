import { forwardRef, type InputHTMLAttributes } from "react";
import { cn } from "@/lib/utils";

export interface InputProps extends InputHTMLAttributes<HTMLInputElement> {
  invalid?: boolean;
}

export const Input = forwardRef<HTMLInputElement, InputProps>(({ className, invalid, ...props }, ref) => (
  <input
    ref={ref}
    aria-invalid={invalid || undefined}
    className={cn(
      "h-8 rounded-md border border-border-strong bg-surface-2 px-3 text-[13px] text-fg transition-colors placeholder:text-fg-subtle",
      "hover:border-fg-subtle focus-visible:border-accent focus-visible:outline-none",
      invalid && "border-danger focus-visible:border-danger",
      className,
    )}
    {...props}
  />
));
Input.displayName = "Input";
