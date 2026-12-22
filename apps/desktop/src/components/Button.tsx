import type { ButtonHTMLAttributes, ReactNode } from 'react';

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: 'primary' | 'secondary' | 'ghost' | 'danger';
  size?: 'md' | 'sm';
  icon?: ReactNode;
  /**
   * Shows a busy mark and ignores activation (`aria-busy`, `aria-disabled`). The
   * button stays focusable, even when `disabled` is set as well: a disabled
   * element would lose the keyboard focus to <body> while the action runs
   * (e.g. during the Polkit dialog of a start).
   */
  busy?: boolean;
}

/** Framework classes (spacy.cloud): plain frame, one primary action, quiet and danger. */
const VARIANT_CLASS: Record<NonNullable<ButtonProps['variant']>, string> = {
  primary: 'sc-btn--primary',
  secondary: '',
  ghost: 'sc-btn--quiet',
  danger: 'sc-btn--danger',
};

export function Button({ variant = 'secondary', size = 'md', icon, busy = false, disabled, className, children, type = 'button', onClick, ...rest }: ButtonProps) {
  const classes = ['sc-btn', VARIANT_CLASS[variant], size === 'sm' ? 'sc-btn--sm' : '', className ?? ''].filter(Boolean).join(' ');
  return (
    <button
      type={type}
      className={classes}
      disabled={disabled && !busy}
      aria-disabled={busy || undefined}
      aria-busy={busy || undefined}
      onClick={busy ? (event) => event.preventDefault() : onClick}
      {...rest}
    >
      {busy ? <BusyMark /> : icon ? <span className="btn__icon" aria-hidden="true">{icon}</span> : null}
      <span>{children}</span>
    </button>
  );
}

/** Three blinking squares of the framework instead of a spinning icon. */
export function BusyMark() {
  return (
    <span className="btn__icon sc-loader" aria-hidden="true">
      <i />
    </span>
  );
}
