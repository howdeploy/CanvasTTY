type CompanionLinkProps = {
  origin: string;
  onError: (message: string) => void;
};

export function CompanionLink({ origin, onError }: CompanionLinkProps) {
  const href = origin + "/mobile/";
  return (
    <a
      href={href}
      onClick={(event) => {
        event.preventDefault();
        void window.canvasTTY.external.openUrl(href).catch((error: unknown) => {
          onError(error instanceof Error ? error.message : String(error));
        });
      }}
    >
      {href}
    </a>
  );
}
