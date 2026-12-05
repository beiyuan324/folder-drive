import type { GlobalThemeOverrides } from 'naive-ui';
import { darkTheme, dateZhCN, zhCN } from 'naive-ui';
import { DESIGN_TOKENS } from './tokens';

export const ACCENT = DESIGN_TOKENS.light.accent;
export const ACCENT_HOVER = DESIGN_TOKENS.light.accentHover;

const { fontFamily, fontFamilyMono, light, dark } = DESIGN_TOKENS;

const controls: GlobalThemeOverrides = {
  Button: {
    borderRadiusMedium: '7px',
    borderRadiusSmall: '6px',
    fontWeight: '500',
    heightMedium: '34px',
    heightSmall: '30px',
  },
  Input: { borderRadius: '7px', heightMedium: '34px' },
  Card: { borderRadius: '8px', titleFontSizeMedium: '15px' },
  Dialog: { borderRadius: '8px' },
  Modal: { borderRadius: '8px' },
  Tag: { borderRadius: '5px' },
  Tooltip: { borderRadius: '6px' },
  Menu: { borderRadius: '6px' },
};

export const lightOverrides: GlobalThemeOverrides = {
  ...controls,
  common: {
    primaryColor: light.accent,
    primaryColorHover: light.accentHover,
    primaryColorPressed: light.accentPressed,
    primaryColorSuppl: light.accent,
    infoColor: light.info,
    successColor: light.success,
    warningColor: light.warning,
    errorColor: light.error,
    bodyColor: light.surface,
    cardColor: light.surface,
    modalColor: light.modal,
    popoverColor: light.modal,
    textColorBase: light.text1,
    textColor1: light.text1,
    textColor2: light.text2,
    textColor3: light.text3,
    borderColor: light.border,
    dividerColor: light.divider,
    hoverColor: light.hover,
    borderRadius: '7px',
    borderRadiusSmall: '5px',
    fontFamily,
    fontFamilyMono,
    boxShadow1: light.shadow1,
    boxShadow2: light.shadow2,
    boxShadow3: light.shadow3,
  },
  Progress: { railColor: light.divider },
  Table: { borderRadius: '0', thColor: light.tableHead, tdColorHover: light.tableRowHover },
  DataTable: { borderRadius: '0', thColor: light.tableHead },
};

export const darkOverrides: GlobalThemeOverrides = {
  ...controls,
  common: {
    primaryColor: dark.accent,
    primaryColorHover: dark.accentHover,
    primaryColorPressed: dark.accentPressed,
    primaryColorSuppl: dark.accent,
    infoColor: dark.info,
    successColor: dark.success,
    warningColor: dark.warning,
    errorColor: dark.error,
    bodyColor: dark.surface,
    cardColor: dark.sidebar,
    modalColor: dark.modal,
    popoverColor: dark.modal,
    textColorBase: dark.text1,
    textColor1: dark.text1,
    textColor2: dark.text2,
    textColor3: dark.text3,
    borderColor: dark.border,
    dividerColor: dark.divider,
    hoverColor: dark.hover,
    borderRadius: '7px',
    borderRadiusSmall: '5px',
    fontFamily,
    fontFamilyMono,
    boxShadow1: dark.shadow1,
    boxShadow2: dark.shadow2,
    boxShadow3: dark.shadow3,
  },
  Progress: { railColor: dark.border },
  Table: { borderRadius: '0', thColor: dark.tableHead, tdColorHover: dark.tableRowHover },
  DataTable: { borderRadius: '0', thColor: dark.tableHead },
};

export { darkTheme, zhCN, dateZhCN };
