/**
 * 统一的表单控件层（2026-12 控件一致性治理）。
 *
 * 目的：把「同一类型的控件」收敛成**同一实现 + 同一默认值**，消除各页各写一套
 * `style={{ width: '100%' }}` / precision / min / placeholder / format 的漂移。
 * 既有的 `DictSelect`（字典下拉）是本层的先例。默认口径集中在 `./constants`。
 *
 * 约定（各组件都遵守）：
 * - **宽度：不强制满宽。** 默认给 `width: '100%'` 仅是「表单栅格/Form.Item 里自适应」的便利默认，
 *   **不是强制值**——使用方随时可用 `style` 覆盖（实现里 `{ ...FULL_WIDTH, ...style }`，style 优先）。
 *   紧凑工具条、表格内联、定宽场景**直接传** `style={{ width: 130 }}` 即可，控件不会强盖。
 * - **placeholder**：文本/下拉默认「请输入」/「请选择」，日期默认「选择日期」「选择月份」「选择年份」。
 * - **数字精度**：金额 precision=2、数量整数 precision=0（可传 precision 覆盖，如单价 4 位）。
 * - **空值**：数字输入 min 默认不限制（页面按需传 min）；受控 value 传 null/undefined 时不强制改。
 *
 * 只统一「展示与输入形态」，不接管业务逻辑；受控/非受控用法与 antd 原生控件一致，
 * 因此可直接替换 `<InputNumber .../>` → `<MoneyInput .../>` 而行为不变。
 */
import { DatePicker, Input, InputNumber, Select } from 'antd';
import type { DatePickerProps, InputNumberProps, InputProps, SelectProps } from 'antd';
import type { TextAreaProps } from 'antd/es/input';
import {
  DATE_FORMAT,
  MONTH_FORMAT,
  YEAR_FORMAT,
  MONEY_PRECISION,
  QTY_PRECISION,
  PLACEHOLDER,
} from './constants';

/** 满宽仅为表单便利默认；使用方传入的 style 会覆盖它（见文件头「宽度：不强制满宽」）。 */
const FULL_WIDTH = { width: '100%' } as const;

/* ---------------- 金额 / 数量 ---------------- */

export interface MoneyInputProps extends Omit<InputNumberProps<number>, 'precision'> {
  /** 小数位；金额默认 2。传 4 表示单价等 hi-precision 场景 */
  precision?: number;
}

/** 金额输入：precision=2、千分位、宽度默认 100%（可 style 覆盖；placeholder 默认空，替换裸 InputNumber 时行为不变） */
export function MoneyInput({ precision = MONEY_PRECISION, placeholder = '', style, ...rest }: MoneyInputProps) {
  return (
    <InputNumber<number>
      style={{ ...FULL_WIDTH, ...style }}
      precision={precision}
      placeholder={placeholder}
      {...rest}
    />
  );
}

export interface QtyInputProps extends Omit<InputNumberProps<number>, 'precision'> {
  /** 小数位；数量默认整数 0 */
  precision?: number;
}

/** 数量输入：默认 precision=0（整数）、宽度默认 100%（可 style 覆盖；placeholder 默认空） */
export function QtyInput({ precision = QTY_PRECISION, placeholder = '', style, ...rest }: QtyInputProps) {
  return (
    <InputNumber<number>
      style={{ ...FULL_WIDTH, ...style }}
      precision={precision}
      placeholder={placeholder}
      {...rest}
    />
  );
}

/** 通用数字输入：不预设 precision（页面自行传），宽度默认 100%（可 style 覆盖） */
export function NumInput({ placeholder = '', style, ...rest }: InputNumberProps<number>) {
  return <InputNumber<number> style={{ ...FULL_WIDTH, ...style }} placeholder={placeholder} {...rest} />;
}

/* ---------------- 日期 ---------------- */

/** 在 antd DatePickerProps 基础上补 picker 的字面量选项（date/month/year）。 */
export type DateFieldProps = Omit<DatePickerProps, 'picker' | 'value' | 'onChange'> & {
  picker?: 'date' | 'month' | 'year';
  value?: DatePickerProps['value'];
  onChange?: DatePickerProps['onChange'];
};

/**
 * 日期控件：统一 format（date=YYYY-MM-DD / month=YYYY-MM / year=YYYY）+ 宽度默认 100%（可 style 覆盖）。
 * 替代裸 `<DatePicker>`（此前多处未写 format、依赖默认，且 placeholder 大小写不一）。
 */
export function DateField({ picker = 'date', format, placeholder, style, ...rest }: DateFieldProps) {
  const fmt =
    format ?? (picker === 'month' ? MONTH_FORMAT : picker === 'year' ? YEAR_FORMAT : DATE_FORMAT);
  const ph =
    placeholder ?? (picker === 'month' ? PLACEHOLDER.month : picker === 'year' ? PLACEHOLDER.year : PLACEHOLDER.date);
  return (
    <DatePicker
      picker={picker}
      format={fmt}
      placeholder={ph}
      style={{ ...FULL_WIDTH, ...style }}
      {...rest}
    />
  );
}

/* ---------------- 下拉 ---------------- */

export interface SelectFieldProps extends SelectProps {
  /** 默认 true（与 DictSelect 一致） */
  allowClear?: boolean;
  /** 默认 true */
  showSearch?: boolean;
}

/** 下拉：默认 allowClear、showSearch（filterOption 按 label 包含）、宽度默认 100%（可 style 覆盖）、placeholder「请选择」 */
export function SelectField({
  allowClear = true,
  showSearch = true,
  placeholder = PLACEHOLDER.select,
  style,
  options,
  ...rest
}: SelectFieldProps) {
  return (
    <Select
      allowClear={allowClear}
      showSearch={showSearch}
      optionFilterProp="label"
      placeholder={placeholder}
      style={{ ...FULL_WIDTH, ...style }}
      options={options}
      {...rest}
    />
  );
}

/* ---------------- 文本 ---------------- */

/** 文本输入：宽度默认 100%（可 style 覆盖）、placeholder「请输入」 */
export function TextInput({ placeholder = PLACEHOLDER.input, style, ...rest }: InputProps) {
  return <Input style={{ ...FULL_WIDTH, ...style }} placeholder={placeholder} {...rest} />;
}

/** 多行文本：宽度默认 100%（可 style 覆盖）、默认 3 行、placeholder「请输入」 */
export function TextArea({ placeholder = PLACEHOLDER.input, rows = 3, style, ...rest }: TextAreaProps & { rows?: number }) {
  return <Input.TextArea style={{ ...FULL_WIDTH, ...style }} rows={rows} placeholder={placeholder} {...rest} />;
}
