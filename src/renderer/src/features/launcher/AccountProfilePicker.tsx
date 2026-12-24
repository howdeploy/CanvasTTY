import type { LocaleId } from "../../../../shared/contracts";
import { UiIcon } from "../../components/UiIcon";
import { t } from "../../lib/i18n";
import { useListboxPopover } from "../../lib/useListboxPopover";

/** A launcher field with an app-rendered, top-layer account menu. */
export function AccountProfilePicker({ profiles, value, disabled, unavailableReason, selectedName, defaultAvailable = true, defaultCli, locale, onChange }: {
  profiles: readonly { id: string; name: string; description: string; available?: boolean }[];
  defaultAvailable?: boolean;
  defaultCli?: string;
  selectedName?: string;
  value: string;
  disabled: boolean;
  unavailableReason?: string;
  locale: LocaleId;
  onChange(value: string): void;
}): React.JSX.Element {
  const { id, close, rootProps, triggerProps, menuProps } = useListboxPopover(locale, disabled);
  const selected = profiles.find(profile => profile.id === value);
  const choose = (next: string): void => { onChange(next); close(true); };
  const option = (optionValue: string, name: string, description: string, available = true): React.JSX.Element => (
    <button key={optionValue} type="button" role="option" className="launch-account-profile__option"
      disabled={!available} aria-selected={available && value === optionValue} tabIndex={-1} data-account-id={optionValue}
      onClick={() => choose(optionValue)}>
      <span className="launch-account-profile__option-copy">
        <strong>{name}</strong>
        <small title={description}>{available ? description : t(locale, "agentCliNotFound")}</small>
      </span>
      {available && value === optionValue && <UiIcon name="done" size={18} />}
    </button>
  );

  return (
    <div className="launch-account-profile" {...rootProps}>
      <button {...triggerProps} className="launch-account-profile__trigger"
        aria-labelledby={`${id}-label ${id}-value`} aria-describedby={unavailableReason ? `${id}-hint` : undefined}>
        <span className="launch-account-profile__copy">
          <small id={`${id}-label`}>{t(locale, "accountProfileChoose")}</small>
          <strong id={`${id}-value`} title={selectedName ?? selected?.name}>{selectedName ?? selected?.name ?? t(locale, defaultAvailable ? "accountProfileDefault" : "accountProfilePrompt")}</strong>
        </span>
        <span className="launch-account-profile__chevron" aria-hidden="true"><UiIcon name="chevron" size={20} /></span>
      </button>
      <div {...menuProps} aria-labelledby={`${id}-label`} className="launch-account-profile__menu">
        {option("", t(locale, "accountProfileDefault"), defaultCli || t(locale, "accountProfileBinaryDefault"), defaultAvailable)}
        {profiles.map(profile => option(profile.id, profile.name, profile.description, profile.available))}
      </div>
      {unavailableReason && <small id={`${id}-hint`} className="launch-account-profile__hint">{unavailableReason}</small>}
    </div>
  );
}
