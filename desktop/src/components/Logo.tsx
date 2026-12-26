export function Logo({ size }: { size: number }) {
  return (
    <svg width={size} height={size} viewBox="40 40 944 944" aria-hidden>
      <defs>
        <linearGradient id="logo-bg" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stopColor="#17313a" />
          <stop offset="1" stopColor="#0a1016" />
        </linearGradient>
        <linearGradient id="logo-a" x1="0" y1="0" x2="0.6" y2="1">
          <stop offset="0" stopColor="#8ff5dc" />
          <stop offset="1" stopColor="#17b89b" />
        </linearGradient>
      </defs>
      <rect x="46" y="46" width="932" height="932" rx="210" fill="url(#logo-bg)" stroke="#fff" strokeOpacity="0.14" strokeWidth="12" />
      <path d="M272 768 L512 256 L752 768" fill="none" stroke="url(#logo-a)" strokeWidth="104" strokeLinecap="round" strokeLinejoin="round" />
      <circle cx="512" cy="650" r="66" fill="#fff" />
    </svg>
  );
}
