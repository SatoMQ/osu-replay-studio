use super::Frame;
use crate::gameplay::Event;

// Distances are sampled in the same gameplay space as the stacked target.
// This pass neither changes a judgement nor assigns a press to an object.
#[derive(Clone,Default,Debug,serde::Serialize)]
pub(super) struct Observation {
    pub samples: usize,
    pub window_map_ms: f64,
    pub max_gap_real_ms: f64,
    pub sampled: bool,
    pub closest_radii: f64,
    pub closest_real_ms: f64,
    pub first_inside_real_ms: Option<f64>,
    pub last_inside_real_ms: Option<f64>,
    pub rises: usize,
    pub held_at_open: bool,
    pub held_at_entry: bool,
    pub competing: bool,
    pub press_real_ms: Option<f64>,
    pub press_radii: Option<f64>,
    pub early_inside: usize,
    pub late_inside: usize,
    boundary: bool,
}

impl Observation {
    pub fn ambiguous(&self)->bool {
        !self.sampled || self.boundary || self.competing || self.rises>1 || (self.rises==0 && self.held_at_open)
    }

    pub fn metrics(&self)->impl Iterator<Item=(&'static str,Option<f64>)> {
        let rounded=|n:f64| (n*1000.).round()/1000.;
        [
            ("sample_count",Some(self.samples as f64)),
            ("half_window_map_ms",Some(self.window_map_ms)),
            ("max_gap_real_ms",Some(self.max_gap_real_ms)),
            ("closest_radii",Some(self.closest_radii)),
            ("closest_real_ms",Some(self.closest_real_ms)),
            ("first_inside_real_ms",self.first_inside_real_ms),
            ("last_inside_real_ms",self.last_inside_real_ms),
            ("rises",Some(self.rises as f64)),
            ("press_real_ms",self.press_real_ms),
            ("press_radii",self.press_radii),
            ("held_at_open",self.held_at_open.then_some(1.)),
            ("held_at_entry",self.held_at_entry.then_some(1.)),
            ("competing",self.competing.then_some(1.)),
            ("incomplete",(!self.sampled).then_some(1.)),
            ("boundary",self.boundary.then_some(1.)),
            ("early_inside",(self.early_inside>0).then_some(self.early_inside as f64)),
            ("late_inside",(self.late_inside>0).then_some(self.late_inside as f64)),
        ].into_iter().filter_map(move |(k,v)|v.map(|n|(k,Some(rounded(n)))))
    }

    pub fn hypotheses(&self, mismatch:bool) -> Vec<&'static str> {
        if mismatch || self.ambiguous() { return vec![]; }
        let mut hints=Vec::new();
        if self.rises==0 && !self.held_at_open {
            if self.early_inside>0 { hints.push("possible_early_tap"); }
            if self.late_inside>0 { hints.push("possible_late_tap"); }
            if hints.is_empty() && self.first_inside_real_ms.is_some() { hints.push("no_observed_tap"); }
        }
        if let (Some(t),Some(d))=(self.press_real_ms,self.press_radii) {
            if d>1. && self.first_inside_real_ms.is_some_and(|a| a>t) { hints.push("arrival_after_press"); }
            if d>1. && self.last_inside_real_ms.is_some_and(|b| b<t) { hints.push("departure_before_press"); }
        }
        if self.closest_radii>1. { hints.push("possible_positioning"); }
        hints
    }
}

fn actions(keys:u32)->u8 { u8::from(keys&5!=0) | (u8::from(keys&10!=0)<<1) }

pub(super) fn observe(frames:&[Frame], events:&[Event], index:usize, rate:f64, cs:f32, budget:&mut usize)->Option<Observation> {
    let event=&events[index];
    let target=event.target.as_ref().filter(|g|g.valid(rate,cs))?;
    observe_target(frames,events,index,rate,cs,budget,target)
}

pub(super) fn observe_target(frames:&[Frame],events:&[Event],index:usize,rate:f64,cs:f32,budget:&mut usize,target:&crate::gameplay::Target)->Option<Observation> {
    let event=&events[index];
    let w=target.window_map_ms;
    let t=event.start_time;
    // One extra 40 real ms on each side for evidence of out-of-window input.
    let span=w+40.*rate;
    let start=frames.partition_point(|f| (f.time_ms as f64)<t-span);
    let end=frames.partition_point(|f| f.time_ms as f64<=t+span);
    let mut o=Observation { window_map_ms:w,closest_radii:f64::INFINITY,
        sampled:start>0 && end<frames.len(),..Observation::default() };
    let mut previous=start.checked_sub(1).map(|i|&frames[i]);
    for f in &frames[start..end] {
        *budget=budget.checked_sub(1)?;
        let time=f.time_ms as f64;
        let dt=time-t;
        let distance=(f64::from(f.x)-target.x).hypot(f64::from(f.y)-target.y)/target.radius;
        let prev=previous.replace(f);
        let held=prev.map_or(0,|p|actions(p.keys));
        let rises=if prev.is_some() {(actions(f.keys)&!held).count_ones() as usize} else {0};
        if let Some(p)=prev {o.max_gap_real_ms=o.max_gap_real_ms.max((time-p.time_ms as f64)/rate);}
        if dt.abs()<=w {
            if o.samples==0 {o.held_at_open=held!=0;}
            o.samples+=1;
            if distance<o.closest_radii {o.closest_radii=distance;o.closest_real_ms=dt/rate;}
            if distance<=1. {
                if o.first_inside_real_ms.is_none() {
                    o.held_at_entry=held & actions(f.keys)!=0;
                    o.first_inside_real_ms=Some(dt/rate);
                }
                o.last_inside_real_ms=Some(dt/rate);
            }
            o.rises+=rises;
            if rises>0 {o.press_real_ms=Some(dt/rate);o.press_radii=Some(distance);}
        } else if distance<=1. {
            if dt<0. {o.early_inside+=rises;} else {o.late_inside+=rises;}
        } else {continue;}
        if rises==0 {continue;}
        o.boundary |= (dt.abs()-w).abs()<=1. || (distance-1.).abs()<0.001;
        // Check all nearby roots, including those outside the requested scope.
        // Unknown geometry (e.g. a slider head) blocks attribution conservatively.
        let first=events.partition_point(|e| e.start_time<time-201.);
        for (j,other) in events.iter().enumerate().skip(first).take_while(|(_,e)|e.start_time<=time+401.) {
            *budget=budget.checked_sub(1)?;
            if j==index {continue;}
            let delta=time-other.start_time;
            o.competing |= other.target.as_ref().is_none_or(|g| {
                !g.valid(rate,cs) || (delta<=g.window_map_ms+1. && (f64::from(f.x)-g.x).hypot(f64::from(f.y)-g.y)<=g.radius+0.001)
            });
        }
    }
    if let (Some(last),Some(next))=(previous,frames.get(end)) {o.max_gap_real_ms=o.max_gap_real_ms.max((next.time_ms as f64-last.time_ms as f64)/rate);}
    // Sampling guard only. Even a dense sample cannot prove a continuous path.
    o.sampled &= o.max_gap_real_ms<=32.;
    if o.rises!=1 {o.press_real_ms=None;o.press_radii=None;}
    (o.samples>0).then_some(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn circle(t: i64) -> Event {
        serde_json::from_value(json!({"objectIndex":0,"objectType":"HitCircle","result":"Miss",
            "startTime":t,"judgements":[],"target":{"x":80,"y":160,"radius":32.01312,
            "rate":1.5,"windowMapMs":99.5}})).unwrap()
    }

    fn samples() -> Vec<Frame> {
        (-17..=17).map(|i| Frame { time_ms: 500+i*10, x: if i<0 {128.} else {80.}, y:160., keys:if i == -3 {5} else {0} }).collect()
    }

    #[test]
    fn diagnostics_offsets_and_competition() {
        let frames=samples();
        let get=|events:&[Event]| observe(&frames,events,0,1.5,5.,&mut 10000).unwrap();
        let one=get(&[circle(500)]);
        assert_eq!(one.rises,1);
        assert_eq!(one.press_real_ms,Some(-20.));
        assert_eq!(one.hypotheses(false),["arrival_after_press"]);
        assert!(one.hypotheses(true).is_empty());
        let mut other=circle(540);
        other.target.as_mut().unwrap().x=128.;
        let two=get(&[circle(500),other]);
        assert!(two.competing && two.hypotheses(false).is_empty());
        assert!(observe(&frames,&[circle(500)],0,1.,5.,&mut 1000).is_none());
        assert!(observe(&frames,&[circle(500)],0,1.5,4.,&mut 1000).is_none());
    }

    #[test]
    fn diagnostics_preserve_gaps_holds_and_multiple_inputs() {
        let mut f=samples();
        let get=|f:&[Frame]| observe(f,&[circle(500)],0,1.5,5.,&mut 10000).unwrap();
        f[14].keys=0;
        assert_eq!(get(&f).hypotheses(false),["no_observed_tap"]);
        for x in &mut f {x.keys=5;}
        assert!(get(&f).hypotheses(false).is_empty());
        f[13].keys=15;
        f[17].keys=15;
        assert_eq!(get(&f).rises,2);
        assert!(get(&f).press_real_ms.is_none());
        f.drain(10..19);
        assert!(!get(&f).sampled);
        assert!(get(&f).hypotheses(false).is_empty());
    }

    #[test]
    fn diagnostics_multiple_explanations_and_boundaries() {
        let mut f=samples();
        let get=|f:&[Frame]| observe(f,&[circle(500)],0,1.5,5.,&mut 1000).unwrap();
        for s in &mut f {s.keys=0;s.x=if (s.time_ms-500).abs()>100 {80.} else {128.};}
        f[5].keys=5;
        assert_eq!(get(&f).hypotheses(false),["possible_early_tap","possible_positioning"]);
        f[5].keys=0;
        f[29].keys=10;
        assert_eq!(get(&f).hypotheses(false),["possible_late_tap","possible_positioning"]);
        f[29].keys=0;
        f[15].x=80.;
        f[18].keys=5;
        assert_eq!(get(&f).hypotheses(false),["departure_before_press"]);
        f[18].keys=0;
        f[27].keys=5;
        f[27].x=80.;
        assert!(get(&f).hypotheses(false).is_empty());
    }

    #[test]
    #[ignore = "requires local R1 pair and reconstructed geometry"]
    fn diagnostics_real_aim() {
        let root=std::path::Path::new("../.tmp");
        let mut data=crate::import::import(&std::fs::read(root.join("p1-bench/real-1.osr")).unwrap(),&std::fs::read(root.join("p1-bench/real-1.osu")).unwrap()).unwrap();
        let game:crate::gameplay::Gameplay=serde_json::from_slice(&std::fs::read(root.join("diagnostic-R1.json")).unwrap()).unwrap();
        let events=&game.reconstructed.objects;
        for (i,e) in events.iter().enumerate().filter(|(_,e)|e.target.is_some()) {
            let g=e.target.as_ref().unwrap();
            assert!((g.x-f64::from(data.objects[i].x)).hypot(g.y-f64::from(data.objects[i].y))<0.001,"stack {i}");
        }
        for (i,press,dist,min,offset) in [(157,-10.,1.41,0.14,25.),(159,1.,1.42,1.42,1.)] {
            let o=observe(&data.frames,events,i,data.clock_rate,data.circle_size,&mut 10000).unwrap();
            assert_eq!(o.window_map_ms,99.5);
            assert_eq!(o.press_real_ms,Some(press));
            assert!((o.press_radii.unwrap()-dist).abs()<0.01);
            assert!((o.closest_radii-min).abs()<0.01);
            assert_eq!(o.closest_real_ms,offset);
            assert!(o.sampled && !o.competing,"{o:?}");
        }
        data.analytics.gameplay=Some(game);
        let src=data.coach_evidence();
        for budget in [4000,12000] {
            let c=src.context_for_question(super::super::CoachScope::Segment {start_ms:49741.,end_ms:50210.},"aim",budget).unwrap();
            let entries=serde_json::to_value(&c.entries).unwrap();
            let find=|id:&str|entries.as_array().unwrap().iter().find(|v|v["id"]==id).unwrap();
            assert_eq!(find("gameplay")["metrics"]["examined_misses"],2.);
            assert_eq!(find("miss-157")["hypotheses"],json!(["arrival_after_press"]));
            assert_eq!(find("miss-159")["hypotheses"],json!(["possible_positioning"]));
            assert_eq!(find("miss-157")["metrics"]["press_real_ms"],-10.);
        }
    }
}
