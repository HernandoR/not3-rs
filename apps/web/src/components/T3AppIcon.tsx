// The production icon, whatever this build's channel.
import appIconUrl from "../assets/app-icon-180.png";

export function T3AppIcon(props: { readonly className?: string }) {
  return <img src={appIconUrl} alt="" className={props.className} />;
}
