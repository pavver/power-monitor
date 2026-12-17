"""The board: every part, its value, footprint, LCSC code and the net on each
pin, placed on one A3 sheet by functional block.

Coordinates are in grid steps of 2.54 mm (100 mil), so every pin lands on
KiCad's connection grid.
"""

from collections import Counter

from schematic import Part, Sheet

STEP = 2.54

R0805 = "Resistor_SMD:R_0805_2012Metric"
R1206 = "Resistor_SMD:R_1206_3216Metric"
C0805 = "Capacitor_SMD:C_0805_2012Metric"
C1206 = "Capacitor_SMD:C_1206_3216Metric"
SOIC8 = "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm"
TSSOP16 = "Package_SO:TSSOP-16_4.4x5mm_P0.65mm"
RJ45 = "Connector_RJ:RJ45_Amphenol_54602-x08_Horizontal"
TERMINAL = "TerminalBlock_Phoenix:TerminalBlock_Phoenix_MKDS-1,5-2-5.08_1x02_P5.08mm_Horizontal"
BUTTON = "Button_Switch_SMD:SW_SPST_PTS645Sx43SMTR92"

# The ESP32 pins each line uses, as power-core/src/serial.rs and pins.rs give them.
GPIO = {
    "BAT_SENSE": 34,
    "MAINS1": 4,
    "MAINS2": 27,
    "INV485_TX": 17, "INV485_RX": 16, "INV485_DE": 18,
    "INV232_TX": 19, "INV232_RX": 39,
    "BMS485_TX": 21, "BMS485_RX": 22, "BMS485_DE": 23,
    "TTL_TX": 25, "TTL_RX": 26,
}
# Module pins whose name is not IOn.
MODULE_NAME = {36: "SENSOR_VP", 39: "SENSOR_VN", 1: "TXD0/IO1", 3: "RXD0/IO3"}


class Board:
    def __init__(self):
        self.sheet = Sheet("power-monitor-v2", "Монітор світла v2: RS485, RS232, BMS")
        self.count = Counter()

    def at(self, x, y):
        return (round(x * STEP, 2), round(y * STEP, 2))

    def part(self, prefix, lib_id, value, xy, nets, footprint, rot=0, lcsc="", note="", nc=False):
        self.count[prefix] += 1
        ref = f"{prefix}{self.count[prefix]}"
        self.sheet.add(Part(ref, lib_id, value, self.at(*xy), nets, footprint, rot, lcsc, note, nc))
        return ref

    def r(self, value, xy, a, b, rot=0, footprint=R0805, lcsc="", note=""):
        return self.part("R", "Device:R", value, xy, {"1": a, "2": b}, footprint, rot, lcsc, note)

    def c(self, value, xy, a, b, rot=0, footprint=C0805, lcsc="", note=""):
        return self.part("C", "Device:C", value, xy, {"1": a, "2": b}, footprint, rot, lcsc, note)

    def text(self, xy, words, size=1.27):
        self.sheet.text(self.at(*xy), words, size)


def esp32(b, x, y):
    nets = {"VDD": "+3V3", "GND": "GND", "EN": "EN", "IO0": "IO0", "TXD0/IO1": "TXD0", "RXD0/IO3": "RXD0"}
    for net, gpio in GPIO.items():
        nets[MODULE_NAME.get(gpio, f"IO{gpio}")] = net
    b.part("U", "RF_Module:ESP32-WROOM-32E", "ESP32-WROOM-32E-N4", (x, y), nets, "RF_Module:ESP32-WROOM-32E", lcsc="C701341", nc=True,
           note="Антена за край плати, під нею без міді")
    b.c("10u", (x - 14, y - 16), "+3V3", "GND")
    b.c("100n", (x - 10, y - 16), "+3V3", "GND", note="Впритул до VDD модуля")
    b.text((x - 16, y - 22), "ESP32-WROOM-32E")


def programming(b, x, y):
    """Reset and boot buttons and the header a USB-UART adapter or ESP-Prog plugs into."""
    b.r("10k", (x, y), "+3V3", "EN")
    b.c("1u", (x + 4, y), "EN", "GND")
    b.part("SW", "Switch:SW_Push", "RESET", (x + 9, y + 6), {"1": "EN", "2": "GND"}, BUTTON)
    b.r("10k", (x, y + 12), "+3V3", "IO0")
    b.part("SW", "Switch:SW_Push", "BOOT", (x + 9, y + 17), {"1": "IO0", "2": "GND"}, BUTTON)
    b.part("J", "Connector_Generic:Conn_01x06", "PROG", (x + 4, y + 26),
           {"1": "GND", "2": "+3V3", "3": "TXD0", "4": "RXD0", "5": "EN", "6": "IO0"},
           "Connector_PinHeader_2.54mm:PinHeader_1x06_P2.54mm_Vertical",
           note="1 GND, 2 3V3, 3 TX модуля, 4 RX модуля, 5 EN, 6 IO0")
    b.text((x - 4, y - 6), "Прошивка: RESET і BOOT, роз'єм для USB-UART або ESP-Prog\n"
                           "Прошити: тримати BOOT, натиснути й відпустити RESET, відпустити BOOT")


def rs485(b, x, y, line, title):
    """A half-duplex transceiver on a logger-layout RJ45: 1 B, 2 A, 3 and 6 GND."""
    a, bb = f"{line}_A", f"{line}_B"
    b.part("U", "Interface_UART:SN65HVD1781", "THVD2450DR", (x, y),
           {"VCC": "+3V3", "GND": "GND", "R": f"{line}_RX", "~{RE}": f"{line}_DE", "DE": f"{line}_DE",
            "D": f"{line}_TX", "A": a, "B": bb}, SOIC8, lcsc="C2672621",
           note="Розпіновка як у SN65HVD1781/MAX3485; шина витримує ±70 В")
    b.c("100n", (x - 6, y - 10), "+3V3", "GND")
    b.r("10k", (x - 12, y - 4), f"{line}_RX", "+3V3", rot=90, note="RX не висить, поки трансивер передає")
    b.r("10k", (x - 12, y + 6), f"{line}_DE", "GND", rot=90, note="Мовчить до старту прошивки")
    b.r("120", (x + 10, y), a, bb, note="Термінатор, завжди ввімкнений")
    b.part("J", "Connector:RJ45", title, (x + 20, y + 1), {"1": bb, "2": a, "3": "GND", "6": "GND"}, RJ45, nc=True,
           note="1 B, 2 A, 3 і 6 GND; 4, 5, 7, 8 вільні")
    b.text((x - 14, y - 14), f"{title}: 1 B, 2 A, 3 і 6 GND (як у логера Deye)")


def rs232(b, x, y):
    """MAX3232 on a Voltronic-layout RJ45: 1 inverter TX, 2 inverter RX, 8 GND."""
    b.part("U", "Interface_UART:MAX3232", "SP3232EEY", (x, y),
           {"VCC": "+3V3", "GND": "GND", "C1+": "CP1+", "C1-": "CP1-", "C2+": "CP2+", "C2-": "CP2-",
            "VS+": "VS+", "VS-": "VS-", "T1IN": "INV232_TX", "R1OUT": "INV232_RX", "T1OUT": "INV232_TXD",
            "R1IN": "INV232_RXD", "T2IN": "GND"}, TSSOP16, lcsc="C13482", nc=True)
    b.c("100n", (x - 12, y - 7), "CP1+", "CP1-")
    b.c("100n", (x + 12, y - 7), "CP2+", "CP2-")
    b.c("100n", (x + 16, y - 3), "VS+", "GND")
    b.c("100n", (x + 20, y - 3), "VS-", "GND")
    b.c("100n", (x - 6, y - 16), "+3V3", "GND")
    b.part("J", "Connector:RJ45", "Інвертор RS232", (x + 28, y + 8), {"1": "INV232_RXD", "2": "INV232_TXD", "8": "GND"},
           RJ45, nc=True, note="1 TX інвертора, 2 RX інвертора, 8 GND; 4 (+12 В інвертора) вільний")
    b.text((x - 14, y - 20), "Інвертор RS232: 1 TX інвертора, 2 RX інвертора, 8 GND (як у Voltronic)")


def ttl(b, x, y):
    """A direct UART to an ANT BMS: VCC, GND, RXD, TXD on a 1.25 mm 4-pin plug. The BMS does not start
    without VCC, so the board feeds it 3.3 V. Series resistors keep a 5 V level off the ESP32."""
    b.r("1k", (x, y), "TTL_TX", "TTL_TXO", rot=90)
    b.r("1k", (x, y + 5), "TTL_RXI", "TTL_RX", rot=90)
    b.part("J", "Connector_Generic:Conn_01x04", "BMS TTL", (x + 11, y + 2),
           {"1": "+3V3", "2": "GND", "3": "TTL_TXO", "4": "TTL_RXI"},
           "Connector_Molex:Molex_PicoBlade_53047-0410_1x04_P1.25mm_Vertical",
           note="1 VCC 3.3 В, 2 GND, 3 RXD BMS (TX плати), 4 TXD BMS (RX плати); порядок звірити з BMS")
    b.text((x - 4, y - 5), "BMS TTL (ANT): 1.25 мм, VCC 3.3 В, GND, RXD, TXD")


def mains(b, x, y, n):
    """The 220 V sensor of sheet 3: LED current ~1 mA through four resistors."""
    p = f"M{n}"
    b.part("J", "Connector:Screw_Terminal_01x02", f"220V {n}", (x, y), {"1": f"{p}_L", "2": f"{p}_N"}, TERMINAL,
           lcsc="C711349", note="DG128-5.0, 300 В; L і N")
    b.r("82k", (x + 6, y - 4), f"{p}_L", f"{p}_1", rot=90, footprint=R1206)
    b.r("82k", (x + 11, y - 4), f"{p}_1", f"{p}_2", rot=90, footprint=R1206)
    b.r("82k", (x + 16, y - 4), f"{p}_2", f"{p}_LED+", rot=90, footprint=R1206)
    b.r("82k", (x + 11, y + 4), f"{p}_LED-", f"{p}_N", rot=90, footprint=R1206)
    b.part("D", "Device:D", "1N4148W", (x + 22, y + 6), {"K": f"{p}_LED+", "A": f"{p}_LED-"}, "Diode_SMD:D_SOD-123",
           note="Захищає світлодіод оптопари від зворотної напруги")
    b.part("U", "Isolator:PC817", "PC817", (x + 30, y),
           {"1": f"{p}_LED+", "2": f"{p}_LED-", "3": "GND", "4": f"MAINS{n}"}, "Package_DIP:SMDIP-4_W9.53mm_Clearance8mm",
           lcsc="C109227", note="LTV-817S, аналог PC817")
    b.r("100k", (x + 40, y - 4), f"MAINS{n}", "+3V3", rot=90)
    b.c("4.7u", (x + 40, y + 3), f"MAINS{n}", "GND")
    b.text((x - 4, y - 9), f"Мережа {n}: ліворуч від оптопари 220 В, зазор до решти ≥ 6 мм")


def power(b, x, y):
    """Battery 6–88 V (up to 72 V LiFePO4 24S) to 3.3 V: LM5163, 100 V synchronous buck, the datasheet's
    Type-3 ripple network (SNVSBB3A, section 7.2), recomputed for 3.3 V at ~300 kHz."""
    b.part("J", "Connector:Screw_Terminal_01x02", "Акумулятор", (x, y), {"1": "BAT+", "2": "GND"}, TERMINAL,
           lcsc="C711349", note="1 плюс, 2 мінус акумулятора")
    b.part("F", "Device:Fuse", "0.5A 125V", (x + 5, y - 4), {"1": "BAT+", "2": "BAT_F"}, "Fuse:Fuse_1206_3216Metric",
           rot=90, note="Запобіжник на ≥100 В")
    b.part("D", "Device:D", "ES1D", (x + 12, y - 4), {"A": "BAT_F", "K": "VIN"}, "Diode_SMD:D_SMA",
           note="200 В: захист від переплутаної полярності")
    # The divider sits before the diode, as on sheet 1: the diode's drop would skew the reading.
    b.r("390k 1%", (x + 8, y + 6), "BAT_F", "BAT_SENSE", rot=90, footprint=R1206, note="Межа виміру ~98 В")
    b.r("10k 1%", (x + 14, y + 9), "BAT_SENSE", "GND")
    b.c("100n", (x + 18, y + 9), "BAT_SENSE", "GND")
    b.part("C", "Device:C_Polarized", "22u 100V", (x + 20, y - 1), {"1": "VIN", "2": "GND"},
           "Capacitor_THT:CP_Radial_D6.3mm_P2.50mm", note="Демпфер довгих дротів акумулятора")
    b.c("2.2u 100V", (x + 24, y - 1), "VIN", "GND", footprint="Capacitor_SMD:C_1210_3225Metric", note="Впритул до VIN")
    b.c("2.2u 100V", (x + 28, y - 1), "VIN", "GND", footprint="Capacitor_SMD:C_1210_3225Metric")
    b.r("1M", (x + 32, y - 6), "VIN", "UVLO", rot=0, footprint=R1206)
    b.r("374k", (x + 32, y + 4), "UVLO", "GND", note="Старт від 5.5 В, зупинка нижче 5.1 В")
    b.part("U", "Regulator_Switching:LM5164DDA", "LM5163DDAR", (x + 46, y),
           {"GND": "GND", "EP": "GND", "VIN": "VIN", "EN/UVLO": "UVLO", "RON": "RON", "FB": "FB", "BST": "BST",
            "SW": "SW"}, "Package_SO:TI_SO-PowerPAD-8_ThermalVias", lcsc="C2873264", nc=True,
           note="Розпіновка та сама, що в LM5164")
    b.r("27k", (x + 36, y + 9), "RON", "GND", note="~300 кГц")
    b.c("2.2n 50V", (x + 58, y - 6), "BST", "SW", rot=90)
    b.part("L", "Device:L", "47u", (x + 64, y - 1), {"1": "SW", "2": "+3V3"}, "Inductor_SMD:L_Sunlord_SWPA6045S",
           rot=90, note="Струм насичення ≥ 1 А")
    b.r("100k", (x + 62, y + 5), "SW", "RAMP", rot=90, note="RA, Type-3")
    b.c("3.3n", (x + 70, y + 5), "RAMP", "+3V3", rot=90, note="CA")
    b.c("150p C0G", (x + 66, y + 10), "RAMP", "FB", note="CB")
    b.r("174k 1%", (x + 74, y + 8), "+3V3", "FB", note="3.3 В = 1.2 × (1 + 174/100)")
    b.r("100k 1%", (x + 74, y + 14), "FB", "GND")
    b.c("22u", (x + 80, y + 2), "+3V3", "GND", footprint=C1206)
    b.c("22u", (x + 84, y + 2), "+3V3", "GND", footprint=C1206)
    b.text((x - 4, y - 9), "Живлення: акумулятор 6–88 В → 3.3 В (LM5163, до 0.5 А)")


def build():
    b = Board()
    power(b, 8, 18)
    esp32(b, 80, 62)
    programming(b, 46, 44)
    rs485(b, 124, 22, "INV485", "Інвертор RS485")
    rs485(b, 124, 52, "BMS485", "BMS RS485")
    rs232(b, 120, 84)
    ttl(b, 88, 88)
    mains(b, 14, 82, 1)
    mains(b, 14, 99, 2)
    # Nets fed through a connector or an inductor, which ERC cannot see as sources.
    for i, net in enumerate(["BAT+", "VIN", "GND", "+3V3"]):
        b.sheet.flag(net, b.at(60 + 6 * i, 110))
    return b
