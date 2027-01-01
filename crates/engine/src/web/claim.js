const PATIENCE = 1500;

export function claim(name) {
  return new Promise((tell) => {
    navigator.locks
      .request(name, { signal: AbortSignal.timeout(PATIENCE) }, () => {
        tell(true);
        return new Promise(() => {});
      })
      .catch(() => tell(false));
  });
}
