import type { GlobalThemeOverrides } from 'naive-ui';
import { darkTheme, dateZhCN, zhCN } from 'naive-ui';
import { DESIGN_TOKENS } from './tokens';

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

function themeOverrides(
  palette: typeof light | typeof dark,
  cardColor: string,
  progressRailColor: string,
): GlobalThemeOverrides {
  return {
    ...controls,
    common: {
      primaryColor: palette.accent,
      primaryColorHover: palette.accentHover,
      primaryColorPressed: palette.accentPressed,
      primaryColorSuppl: palette.accent,
      infoColor: palette.info,
      successColor: palette.success,
      warningColor: palette.warning,
      errorColor: palette.error,
      bodyColor: palette.surface,
      cardColor,
      modalColor: palette.modal,
      popoverColor: palette.modal,
      textColorBase: palette.text1,
      textColor1: palette.text1,
      textColor2: palette.text2,
      textColor3: palette.text3,
      borderColor: palette.border,
      dividerColor: palette.divider,
      hoverColor: palette.hover,
      borderRadius: '7px',
      borderRadiusSmall: '5px',
      fontFamily,
      fontFamilyMono,
      boxShadow1: palette.shadow1,
      boxShadow2: palette.shadow2,
      boxShadow3: palette.shadow3,
    },
    Progress: { railColor: progressRailColor },
    Table: { borderRadius: '0', thColor: palette.tableHead, tdColorHover: palette.tableRowHover },
    DataTable: { borderRadius: '0', thColor: palette.tableHead },
  };
}

export const lightOverrides = themeOverrides(light, light.surface, light.divider);
lightOverrides.Button = {
  ...controls.Button,
  colorPrimary: '#06583F',
  colorError: '#951D25',
  colorInfo: '#005AB8',
  colorHoverInfo: '#004D9E',
  colorFocusInfo: '#004D9E',
  colorPressedInfo: '#003F82',
  colorWarning: '#794B00',
  colorHoverWarning: '#633D00',
  colorFocusWarning: '#633D00',
  colorPressedWarning: '#503100',
  textColorTextWarning: '#794B00',
  textColorTextHoverWarning: '#633D00',
  textColorTextFocusWarning: '#633D00',
  textColorTextPressedWarning: '#503100',
};
lightOverrides.Tag = {
  ...controls.Tag,
  textColorInfo: '#005AB8',
  textColorWarning: '#845500',
  textColorSuccess: '#186A30',
  textColorError: '#B42329',
};
export const darkOverrides = themeOverrides(dark, dark.sidebar, dark.border);

export { darkTheme, zhCN, dateZhCN };
