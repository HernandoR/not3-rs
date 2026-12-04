import type { SVGProps } from "react";

// The "≠3" mark. The T3 logo belongs to the upstream project and is not reused.
export function T3Wordmark(props: SVGProps<SVGSVGElement>) {
  return (
    <svg {...props} viewBox="0 0 99.4 60" xmlns="http://www.w3.org/2000/svg">
      <path
        d="M4 18H46V26H4ZM4 34H46V42H4ZM34 4H41L19 56H12ZM56 6H94V14H56ZM66 26H94V34H66ZM56 46H94V54H56ZM86 6H94V54H86Z"
        fill="currentColor"
      />
    </svg>
  );
}
