// City centres with their Chinese names. A computer's place comes from the address it
// connects from; when that lands near one of these, the familiar name is used.
export const cities: Record<string, [string, number, number]> = {
  sydney: ["悉尼", 151.21, -33.87],
  melbourne: ["墨尔本", 144.96, -37.81],
  auckland: ["奥克兰", 174.76, -36.85],
  beijing: ["北京", 116.4, 39.9],
  shanghai: ["上海", 121.47, 31.23],
  hangzhou: ["杭州", 120.15, 30.27],
  guangzhou: ["广州", 113.26, 23.13],
  shenzhen: ["深圳", 114.06, 22.55],
  chengdu: ["成都", 104.07, 30.67],
  chongqing: ["重庆", 106.55, 29.56],
  wuhan: ["武汉", 114.3, 30.59],
  nanjing: ["南京", 118.8, 32.06],
  xian: ["西安", 108.94, 34.34],
  qingdao: ["青岛", 120.38, 36.07],
  tianjin: ["天津", 117.2, 39.13],
  hongkong: ["香港", 114.17, 22.32],
  taipei: ["台北", 121.56, 25.04],
  tokyo: ["东京", 139.69, 35.68],
  osaka: ["大阪", 135.5, 34.69],
  seoul: ["首尔", 126.98, 37.57],
  singapore: ["新加坡", 103.82, 1.35],
  bangkok: ["曼谷", 100.5, 13.75],
  jakarta: ["雅加达", 106.85, -6.21],
  mumbai: ["孟买", 72.88, 19.08],
  dubai: ["迪拜", 55.27, 25.2],
  london: ["伦敦", -0.13, 51.51],
  paris: ["巴黎", 2.35, 48.86],
  frankfurt: ["法兰克福", 8.68, 50.11],
  helsinki: ["赫尔辛基", 24.94, 60.17],
  amsterdam: ["阿姆斯特丹", 4.9, 52.37],
  moscow: ["莫斯科", 37.62, 55.75],
  cape: ["开普敦", 18.42, -33.93],
  saopaulo: ["圣保罗", -46.63, -23.55],
  losangeles: ["洛杉矶", -118.24, 34.05],
  sanjose: ["圣何塞", -121.89, 37.34],
  seattle: ["西雅图", -122.33, 47.61],
  portland: ["波特兰", -122.68, 45.52],
  chicago: ["芝加哥", -87.63, 41.88],
  dallas: ["达拉斯", -96.8, 32.78],
  virginia: ["北弗吉尼亚", -77.49, 39.04],
  newyork: ["纽约", -74.01, 40.71],
  toronto: ["多伦多", -79.38, 43.65],
  vancouver: ["温哥华", -123.12, 49.28],
};

export type Place = { name: string; country?: string; lat: number; lon: number };
export type Spot = { key: string; name: string; lon: number; lat: number };

/** Where to draw a machine: its resolved place, else a city key set by hand. */
export function spot(place?: Place | null, city?: string): Spot | undefined {
  if (place && Number.isFinite(place.lat) && Number.isFinite(place.lon)) {
    let near: Spot | undefined,
      best = 1.2;
    for (const [key, [name, lon, lat]] of Object.entries(cities)) {
      const d = Math.hypot(
        (lon - place.lon) * Math.cos((lat * Math.PI) / 180),
        lat - place.lat,
      );
      if (d < best) [best, near] = [d, { key, name, lon, lat }];
    }
    return (
      near ?? {
        key: `${place.lon},${place.lat}`,
        name: place.name,
        lon: place.lon,
        lat: place.lat,
      }
    );
  }
  if (city && Object.hasOwn(cities, city)) {
    const [name, lon, lat] = cities[city];
    return { key: city, name, lon, lat };
  }
}
